# Integrating the Sorcery engine

[Overview](../README.md) · [Deck registration](#deck-registration) · [Hosting](#hosting-a-match) · [Event log](#event-log) · [Local play](#trusted-play) · [Simulation](#policy-simulations) · [Replay](#recovery-and-diagnostics) · [Action reference](actions.md)

The central unit of interaction is a **decision**. A turn can contain many
decisions. The seat that responds to an effect can differ from the active
seat. Let the engine tell you who can act after each reply. A UI that only
alternates seats will miss responses during opening and interruptions.

| If you are building | Read these sections |
| --- | --- |
| A deck builder or importer | [Deck registration](#deck-registration) |
| A game server or tabletop client | [Hosting a match](#hosting-a-match) · [Event log](#event-log) · [Action reference](actions.md) |
| A bot, simulator or analytics tool | [Trusted play](#trusted-play) · [Policy simulations](#policy-simulations) · [Recovery and diagnostics](#recovery-and-diagnostics) |

Use `sorcery_engine::session` for the common types and constructors. The
[crate root](../src/lib.rs) lists the specialized modules. Build the full
reference with `cargo doc --locked --all-features --no-deps --open`.
The default features cover registration, play, simulations and hook traces.
For serialized decisions, recovery logs and snapshots, enable `ecs-replay`
in the application manifest.

```toml
[dependencies]
sorcery-engine = { git = "https://github.com/caspiano/sorcery-engine.git", features = ["ecs-replay"] }
```

Commit your application’s `Cargo.lock` to keep builds on the same engine
revision. To pin a specific commit in the manifest, add `rev` to the dependency
with the full Git commit hash.

## Deck registration

Resolve external names with `CardId::from_name`. Its `UnknownCardName` error
holds the unrecognized name, so the importer can correct it. `card_by_name`
does the same lookup and returns an `Option`. Keep the original names and
quantities if users need to edit or migrate a deck. Numeric catalogue IDs are
local to a build.

For example, a builder can validate a complete Constructed list in two rows.
The two exceptions here are independent. Magician removes the Atlas and
Grey Wolves removes its own Spellbook copy cap. Replacing Magician with
Sorcerer leaves the Wolves legal but creates an Atlas shortfall.

```rust
use sorcery_engine::session::*;

let mut rows = [
    DeckEntry { zone: DeckZone::Avatar, card: card_by_name("Magician").unwrap(), quantity: 1 },
    DeckEntry { zone: DeckZone::Spellbook, card: card_by_name("Grey Wolves").unwrap(), quantity: 60 },
];
assert_eq!(validate_entries(GameFormat::Constructed, &rows), Ok(()));
rows[0].card = card_by_name("Sorcerer").unwrap();
assert_eq!(validate_entries(GameFormat::Constructed, &rows),
           Err(vec![DeckViolation::TooFew(DeckZone::Atlas, 0, 30)]));
```

`validate_entries` combines repeated rows for copy checks. Each quantity must
be positive. Keep unresolved imports and the maybeboard outside these four
zones. The Collection is a registered pile. Resolve pre-game choices in the
name, for example `Treasure Map [X=A1]`. Seeker counts different valid marks
separately. An unmarked Map still needs a choice.

| Format | Minimum Spellbook | Minimum Atlas | Collection and ordinary rarity policy |
| --- | ---: | ---: | --- |
| Constructed | 60 | 30 | Up to 10 Collection cards. Count them toward copy caps. |
| Casual | 60 | 30 | No size cap. Ordinary rarity caps count the main piles. |
| Limited | 24 | 12 | No size cap or ordinary rarity caps. |

Avatar and card exceptions (Magician, Pathfinder, Duplicator, Grey Wolves,
Relentless Crowd) are enforced automatically; see [DeckRules](../src/deck.rs)
for incremental edit checks. Event bans and Limited pool ownership are left
to the organizer.

### Comparing and exporting lists

Use `DeckSpec::registration_key()` to deduplicate lists or detect mirror matches
within a catalogue build. It ignores order within each pile and preserves the
avatar, quantities, Collection and pre-game marks. Generate a fresh key after
edits. Keep the original deck order for shuffling and replay.

`CardId` equality groups copies by definition. Compare `card.registered()`
when marks matter. Displaying this value on a validated card produces a name
such as `Treasure Map [X=A1]` that `card_by_name` can read back. Runtime copy
serials stay out of exported lists.

### From list to match

`DeckSpec` holds an avatar and three ordered vectors with one entry per copy.
Build one from card names with `DeckSpec::new`, then `spellbook`, `atlas` and
`collection`. Each call adds copies to the end of its pile. Marked names such
as `Treasure Map [X=A1]` work too. The order of copies affects the deal, so
retain it to reproduce one.

Use `deck.validate(format)` for a single expanded list. Handle the returned
`Vec<DeckViolation>` by variant for UI messages or localization.

```rust
use sorcery_engine::session::*;

fn opening() -> Result<Session, Box<dyn std::error::Error>> {
    let deck = DeckSpec::new("Magician")?.spellbook(60, "Grey Wolves")?;
    Ok(Session::new(GameConfig::new([deck.clone(), deck]).seed(17))?)
}
let session = opening().unwrap();
assert_eq!(session.pending_players().count(), 2);
assert_eq!(session.revision(), 0);
```

`GameConfig::new` selects Constructed, starts with `Player::P0` (seat 0) and
uses seed 0. Change these with `format`, `first_player` and `seed`. Choose a
new seed for each match, because the same seed and decks give the same deal.

`GameConfig::references` holds one optional public reference card per seat
(e.g., Dragonlord's Unique Dragon, exposed in `observation.players[seat].reference`;
most games use `[None; 2]`, the default). Set them with
`GameConfig::references`. Validate references separately with
`DeckRules::validate_reference(avatar, reference)`. Harbinger discount squares
appear in `observation.players[seat].marked_cast_squares` as bit `1u32 << sq`.

Call `GameConfig::validate` to check registrations without consuming the config
(`Session::new` and `GameConfig::deal` validate before shuffling). For short
study decks or excess copies, use `Session::for_study` or
`GameConfig::deal_for_study` (which still check structural invariants); keep
study fixtures out of hosted registration.

## Optional tournament rules

The [Codex tournament example](https://sorcerytcg.com/codex/c50ff53f-9b65-4695-8cf5-082a2a890106) gives the
second player a private look after both mulligans. A separate [death blow rule](https://sorcerytcg.com/codex/2cffd099-b5f5-4af6-9ce9-966ac6d1306c)
allows play to continue after simultaneous death blows. Both are off by
default and work with any deck format. Agree on the rules before dealing.

```rust
use sorcery_engine::session::{GameConfig, Session, SetupError, TournamentRules};

fn event(config: GameConfig) -> Result<Session, SetupError> {
    Session::new_with_rules(config, TournamentRules {
        second_player_look: true,
        ignore_simultaneous_death_blows: true,
    })
}
```

For local play use `config.deal_with_rules(rules)`. With `ecs-replay`,
`Session::recording_with_rules(config, rules, build)` saves the options
alongside the deal. Logs without options use the standard rules.

After both mulligans, the second player can decline with
`ChooseDeck { deck: None }` or choose a nonempty pile. Only that player
sees its top card in `known_atlas` or `known_spellbook`. `ChooseBottom`
keeps the card on top or sends it to the bottom. The prompt uses
`Phase::Start` at turn zero. Turn one begins after the choice or immediately
if both piles are empty. Use `pending_players()` to route these decisions.

If both Avatars receive a death blow in one batch after prevention and
replacement effects, the standard result is a draw. With the event rule
enabled both stay at death’s door. A later single death blow can win the game.

## Hosting a match

Keep one [Session](../src/session.rs) per match. Your server owns the
connection and maps each authenticated participant to a player. The session
owns the game, current revision and any outstanding Atlas commitment.

1. Call `pending_players()` to find the eligible viewers. Both seats can decide
   during opening. The list is empty after the match ends.
2. Keep the original `decision(viewer)` on the host. Send its projected fields
   to that viewer with a request ID bound to match, viewer and revision.
   `Decision::seat()` can differ from the viewer.
3. Resolve the request ID to the original decision. Submit a listed reply,
   a selected route or a subset from an offered cargo group. Refresh all requests after success,
   including the other seat's opening request. A refusal preserves the revision.

| Reply | List on the decision | Meaning |
|---|---|---|
| `Choice::Visible(i)` | `observation().visible_choices` | Seat-visible action, including activated abilities |
| `Choice::Stolen(i)` | `observation().stolen_choices` | Spell held by a Pith Imp, identified without hidden slots |
| `Choice::Special(i)` | `special_choices()` | Cargo IDs or an atlas commitment |
| `Choice::Cargo { .. }` | `cargo_groups()` | One simultaneous subset selected with `cargo_choice` |
| `Choice::Route { .. }` | `observation().visible_choices` | A voluntary route built with `route_extensions` and matched by `route_choice` |

For example, this helper finds the index of a keep in the current request.
A remote host instead receives the tagged index from the player and looks up
the original decision by request ID.

```rust
use sorcery_engine::session::*;

fn keep(session: &mut Session, viewer: Player, request: &Decision)
    -> Result<(), SubmitError>
{
    let choices = &request.observation().visible_choices;
    let index = choices.iter().position(|a| *a == Action::KeepHand)
        .ok_or(SubmitError::InvalidChoice)?;
    session.submit(viewer, request, Choice::Visible(index))
}
```

In local games, tests and bots, `session.play(player, action)` does this lookup
and returns the events that player can see. It fails with
`PlayError::NotDeciding` when the player has no decision and
`PlayError::NotOffered` when the action is not a visible choice.
Do not use `play` for remote replies. It always reads the current decision, so
it cannot detect that a client answered an earlier one.

For a search across several zones, the visible choices distinguish hand
positions and cemetery occurrences from spellbook definitions. If searching
the spellbook is optional, submit `SearchSpellbook` before displaying its
results. Refresh the decision and use `ChooseFoundCard` to take a card or
finish empty-handed. That commitment requires a shuffle even if the chosen
card comes from hand or cemetery. A payment can restrict the available zones.

| Search result | What to show |
| --- | --- |
| `SearchPick::Spellbook(card)` | One identity for equivalent eligible copies. The choice index reveals no deck position. |
| `SearchPick::SpellbookOccurrence { card, occurrence }` | One choice per matching copy when taking different copies can change the remaining order. The zero-based occurrence counts matching copies inside the search. |
| `SearchPick::Collection { owner, index, card }` | The selected owner's physical copy. |
| `SearchPick::Hand(index)` or `SearchPick::Cemetery(CemeteryCard { owner, index })` | The occurrence in the indicated pile. |

Read `auras[i].tapped` independently of its animation (an absent `tapped`
field in JSON means false). For opponent hands, `players[opponent].revealed_hand`
lists faces known to this viewer, and `players[i].hand_backs` gives back-grouped
totals without disclosing order; use `ecs::observation::public_hands` for a
public display. Public top-of-deck reveals appear in
`players[seat].revealed_spellbook_top`; private peeks appear in `known_spellbook`
or `looked_deck` (ordered according to `bottom_first` and indexed by
`ChooseLookedDeckCard` / `ChooseDeckOrder`). A spectator must never receive
a seat's observation.

The [special choices](../src/session/offers.rs) preserve private information.
A cargo choice groups passengers and artifacts by live IDs. A blind Atlas commitment
consumes one revision. The next request restricts
that viewer to placement or reveal for the chosen source. The underlying
game advances when that follow-up succeeds. Persist both replies.

When more than 65,535 cargo combinations are available, use
`decision.cargo_groups()`. Each menu lists a carrier, direction, sorted IDs
and passenger limit. Send the selected IDs to the host, which calls
`decision.cargo_choice(group, &artifacts, &passengers)` and submits the
result against that decision. Never convert board slots into client IDs.

The serialized decision contains `revision`, `seat`, `view`, `special` and
an optional `cargo` array. Only the host retains the reply mapping. Never send the game,
raw offers, internal errors or a replay to a client. If `has_choices()` is
false, pause for trusted handling. A nonempty list alone cannot prove full
coverage of a card. The standalone observation helpers have narrower contracts.
They do not issue session requests.

### Event log

After an accepted submission, read viewer-safe events with
`session.events_since(viewer, since_revision)` or `session.last_events(viewer)`.
Pass a `Player` directly (through `From<Player> for Viewer`),
`Viewer::spectator()` for a public-only feed, or
`Viewer::spectator_with_hands([bool; 2])` for opt-in hand reveals. Hidden zone
moves set `card` to `None` and keep the `Spellbook` or `Atlas` card back.

```rust
use sorcery_engine::session::*;

let deck = DeckSpec::new("Magician").unwrap().spellbook(60, "Grey Wolves").unwrap();
let mut session = Session::new(GameConfig::new([deck.clone(), deck]).seed(17)).unwrap();
session.play(Player::P0, Action::KeepHand).unwrap();
session.play(Player::P1, Action::KeepHand).unwrap();

// The first keep changes nothing public. The second starts turn one.
let events = session.events_since(Viewer::spectator(), 0);
assert_eq!(events.len(), 1);
assert_eq!(events[0].revision, 2);
assert!(matches!(events[0].kind, EventKind::Phase { turn: 1, .. }));
assert!(session.events_since(Viewer::spectator(), session.revision()).is_empty());
```

### Choice and operand details

See the [action and operand reference](actions.md) for labelling shared
choices (`Observation::choice_purpose`), random outcomes, controlled turns,
and wake choices.

### Resolving effects and responses

Show `pending_casts` to both seats while a paid spell waits for cast
triggers (each pair gives controller and declared spell, outer before nested).
During defense, submit each `ChooseDefender` and refresh before reusing any
`Defend` bitmask. See the [action reference](actions.md#declaring-a-spell)
for resolution-time choices.

### Choosing a movement route

A flying minion with Seven-League Boots can reach the same site along many
different paths. A decision offers representative routes to keep its size
bounded. During Move and Attack or a defender's route choice, start with
`MovePath::default()` and ask the host for extensions. Each returned path
adds one step. Show its `destination()` as a possible next stop. The player
can explore different paths using the same decision until they submit one.
For a Move and Attack activation with zero steps, submit the offered empty
`MoveByPath`. The unit taps and can still attack where it stands.

This helper submits up to `MovePath::CAPACITY` steps (currently 27). Use
it for a complete short route or the first 27 steps of a longer one.

```rust
use sorcery_engine::{grid::Loc, session::*};

fn via(session: &mut Session, player: Player, decision: &Decision,
       unit: u16, stops: &[Loc]) -> Result<(), SubmitError> {
    let mut path = MovePath::default();
    for &stop in stops {
        path = session.route_extensions(player, decision, unit, path)?
            .into_iter().find(|p| p.destination() == Some(stop))
            .ok_or(SubmitError::InvalidChoice)?;
    }
    let reply = decision.route_choice(unit, path).ok_or(SubmitError::InvalidChoice)?;
    session.submit(player, decision, reply)
}
```

The host checks the viewer, revision, unit and route. Short paths resolve
immediately. A full voluntary prefix leaves the unit in place and untapped
until its controller finishes declaring the route. Refresh the decision
after every submission. Use `Choice::Visible(i)` for the offered operations.

| Visible action | Effect |
| --- | --- |
| `ChooseStep { dest: Some(next) }` | Add one destination to the declaration. |
| `FinishSelection` | Commit the entire route and begin movement, even if more steps were available. |
| `ChooseStep { dest: None }` | Discard a prefix that ends away from a required destination and choose a route again. |

The route menu accounts for ongoing effects (such as Silence) but cannot
predict arrival triggers. When a route depends on an expected trigger, build
an explicit path with `MovePath::from_steps` and submit it via
`decision.route_choice` (or `Action::MoveByPath` in trusted play). When the
next observation has `ChoicePurpose::ContinueRoute { unit_id }`, append
additional chunks of up to 27 steps through `route_choice` (duplicate directed
edges reject the reply). On commitment, the engine taps the unit and validates
each step against the live board, stopping early if an expected trigger did
not occur.

### Handling incomplete choices

Use `observe(viewer)` for waiting players and `decision(viewer)` when a reply
is due. A blank `visible_choices` list can still have stolen, special, or
cargo choices; if `has_choices()` is false for a pending seat, pause for
trusted review rather than auto-passing. Use `session.check_projection(&decision)`
and `session.unrepresented_actions(&decision)` privately in tests to audit
projection coverage. Use `Session::from_study_state(state)` to test hosted
sessions from a constructed state.

### Lifetimes and replies

| Value | Owner | Reuse until |
| --- | --- | --- |
| Registration key | Deck index | A card, mark, pile membership or avatar changes |
| Ordered deck | Match setup | The deal consumes the list |
| Decision and private replies | Host, per match and viewer | Any accepted reply advances the revision |
| Observation | Viewer | The corresponding request expires |

Keep the original `Decision` on the host—a serialized observation alone cannot
recover private or stolen reply mappings. Serialize all writes per match. As
shown in [stale_decision.rs](../examples/stale_decision.rs), any accepted reply
advances `revision` and invalidates every outstanding request (even for the
other seat during simultaneous mulligans).

| `SubmitError` | Host response |
| --- | --- |
| `Stale` | Discard the expired request and check `pending_players()`. |
| `WrongViewer` | Refuse and verify the authenticated seat. |
| `InvalidChoice` | Check the list tag and index against the original request. |
| `Rejected` | Keep the diagnostic private; inspect before retrying. |

On refusal, state and revision are unchanged. On success, persist the accepted
reply before acknowledging if crash recovery is required.

## Trusted play

The [action vocabulary](../src/actions/types.rs) lives in
`sorcery_engine::actions` alongside legal move generation (with
`sorcery_engine::engine` re-exports preserved). See the
[action and operand reference](actions.md) for card-specific operands
(`PullApart`, `ActivateAbility`, `ActivateSite`, prevention, volleys, and
`CastResponse`).

### Applying a decision

Import `sorcery_engine::prelude::*` for local play or use `game` for explicit
imports. Start with a checked deal as in the [opening example](../examples/opening.rs).
The opening can have two pending decisions. During a controlled turn,
`player()` identifies the chooser and `seat()` identifies whose resources
they use. Query again after every move.

```rust
use sorcery_engine::prelude::*;

fn step(game: &mut GameState) -> Result<bool, ActionError> {
    let Some(decision) = game.pending_decisions().next() else { return Ok(false) };
    let player = decision.player();
    let Some(action) = decision.actions().first().copied() else { return Ok(false) };
    game.apply(player, action)?;
    Ok(true)
}
```

`actions` and `apply` share the built-in registry. For a custom registry,
pair `actions_with(player, rules)` with `apply_with(player, action, rules)`.
Reuse a vector with `actions_into` or `actions_into_with`. To collect hook hits
call `apply_traced(player, action, rules, &mut trace)` and clear the trace
between moves. Only use the low-level `*_without_hooks` functions in
fixtures that deliberately omit scripts.

Match `ActionError` variants to handle refusals. Log the diagnostic privately.
A rejected local action can mutate the position. Discard the failed branch
or use `Session` for transactional submission.

For an external catalogue index, use `CardId::try_from(index)` with a
`usize` or `u16`. Check an existing ID with `try_def()`. Use
`CardMark::try_from(*b"A1")` for a printed coordinate and
`card.with_mark(mark)` to check the card accepts that mark.

### Selecting cargo by live ID

For trusted play, `grouped_actions(player)` returns ordinary actions in
engine order and a separate list of cargo groups. Each group describes one
carrier and direction. Use `artifacts()` and `passengers()` to list eligible
IDs and `passenger_limit()` to bound the selection. This avoids building
every subset when a player already knows which items to move.

```rust
use sorcery_engine::prelude::*;

fn pickup(game: &mut GameState, player: PlayerId, carrier: u16,
          artifacts: &[u16], passengers: &[u16]) -> Result<(), ActionError> {
    game.apply_cargo(player, carrier, true, artifacts, passengers)
}
```

Use `false` to drop. Empty, duplicate, ineligible or oversized selections
return `ActionError::InvalidChoice`. The IDs are resolved against the current
position immediately before execution. With custom hooks, pair
`grouped_actions_with` with `apply_cargo_with`. A raw action obtained from
`CargoGroup::select` contains position-specific masks. Discard it after
any mutation, including a reorder of the same units.

### Standalone damage and strikes

`engine::strike_unit` and `effects::deal_damage_from` can pause for redirection,
modifier order, or prevention. Start a hit only with no decision pending,
resolve replies via `state.response_player()` / `state.actions(player)` /
`state.apply(player, action)`, then call `engine::check_state_based_with` and
`engine::finish_action` once settled.

For checked study-state edits, use `effects::try_move_unit_to`,
`ecs::lifecycle::spawn_batch`, and the fallible `try_push` / `try_insert` /
`try_extend_from_slice` pool methods.

## Policy simulations

`policy_actions_with` and `policy_actions_into_with` preserve exhaustive order
up to 65,535 cargo combinations. Above that limit, policy candidates include
individual items and full loads. Simulations use this same policy subset.
Use grouped actions to consider arbitrary loads on crowded boards.
The exhaustive `actions` family can require exponential memory.

The [match runner](../src/simulation.rs) takes a fresh deal. It returns
`SimulationError` for an invalid opening, format or action budget.
Without explicit limits the runner uses the deal's format and a cap of
65,535 actions. A bare count such as `.limits(256usize)` selects Constructed.
For Limited, pass `GameLimits` with the deal's format, action cap and idle rounds.
Select a custom registry before installing the policy. Both seats keep
by default. The optional observer enables tracing. All callbacks have
access to private information.

```rust
use sorcery_engine::{prelude::*, simulation::{GameOutcome, SimulationError}};

fn trial(game: GameState, rules: &StaticScriptRegistry) -> Result<GameOutcome, SimulationError> {
    Simulation::new()
        .registry(rules)
        .limits(256usize)
        .opening(|_| Action::KeepHand)
        .policy(|mut turn| turn.legal_actions()[0])
        .observer(|event| {
            println!("player {} chose {:?}, {} hooks fired",
                event.player, event.action, event.trace.len());
        })
        .run(game)
}
```

This test policy assumes a nonempty candidate list. For positions where
you must pause on an empty list, use the trusted action loop instead.

Separate `Victory`, `DeckOut` and `RulesDraw` from budget outcomes in your
reports. `DrawPass` classifies an idle streak at the cap. `ActionCap`
means the budget expired without that classification. `Blocked` includes
the rejected action and diagnostic in `GameOutcome::blocked`. Retain the
seed, input order and policy version for investigation.

To compare two plays at one decision, clone the same trusted `GameState`
for each candidate, apply each on its own branch and discard refused
branches. Continue with the local action loop. The match runner requires
a fresh opening. A search policy that can inspect the entire state can see
future draws, so use seat projections when measuring player-visible play.

## Semantic queries

Enable the `analysis` feature to query compiler-generated dependency reports
(`Analysis::from_slice`) generated with
`cargo run --locked --example codegen -- --analysis`. See
[codegen/analysis.md](../codegen/analysis.md) for the CLI and report schema.

## Recovery and diagnostics

With `ecs-replay`, the `replay` module groups recovery logs, snapshots and
random tapes. Start with `Session::recording(config, build)`, persist
`session.replay()` privately and use `Replay::restore` with the same independently
pinned build ID covering source, registry and catalogue. Schema 1 records the
deal and ordered accepted list indices. Choice ordering is build-specific.
`Session::concede` ends the log with a concession and marks it schema 2, which
builds that predate it refuse with `ReplayError::Incompatible`.
Typed activations, private looks and payment choices change action shapes
and can change the number and order of replies. Keep older logs with the
build that produced them. Authenticate logs before loading them and issue
new requests after restoration.

For example, this recovery check uses an in-memory log. In an application,
serialize the borrowed log before dropping the original session, then load it
as an owned `Replay` from authenticated storage.

```rust
use sorcery_engine::session::*;

# #[cfg(feature = "ecs-replay")]
fn recover(log: Replay, pinned_build: &str) -> Result<Session, ReplayError> {
    let restored = log.restore(pinned_build)?;
    for viewer in restored.pending_players() {
        let request = restored.decision(viewer).unwrap();
        assert_eq!(request.revision(), restored.revision());
    }
    Ok(restored)
}
```

A replay reconstructs the match by reissuing choices. The build ID is a
value the host supplies and checks. Choose it independently of the uploaded
log. Keep the original ordered decks and treat the log as secret. For crash
recovery, test a restore between a blind Atlas commitment and placement as
well as after ordinary actions. See the [log implementation](../src/session/replay.rs).

For debugging, enable `ecs-replay` and call `ecs::snapshot::attempt` once
in place of the normal apply call; it returns a privileged JSON record
(including refused attempts, hidden zones, randomness and observations).
For throughput use `engine::apply_action_with::<false, _>`, or pass `<true, _>`
with a reusable `Vec<effects::TraceHit>` for lightweight hook counts. Run the
[telemetry example](../examples/telemetry.rs) to inspect the JSONL envelope:

```sh
cargo run --locked --features ecs-replay --example telemetry > opening.jsonl
```

Treat snapshots and telemetry files as privileged; never send them to clients.

## Verify an integration

Run the examples and tests from the engine checkout:

```sh
cargo run --locked --example stale_decision
cargo run --locked --example opening
cargo test --locked --features ecs-replay
```

Before enabling a card pool, exercise registration errors, simultaneous
opening replies, opposing-seat responses, private choices, terminal games,
and replay restoration (verifying that pre-restore request IDs are rejected).
See [verification/README.md](../verification/README.md) for Lean and property
checks and [spec/README.md](../spec/README.md) for rules and evidence.
