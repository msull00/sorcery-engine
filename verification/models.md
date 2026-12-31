# Models and engine comparisons

See the [verification guide](README.md) for commands and [limits](limits.md)
for property-test boundaries. The [Rust harness](../tests/lean/main.rs) builds
the Lean library once and compares engine behavior against fresh
[trace output](traces/) and shared [fixtures](fixtures/).

| Topic | Reference |
| --- | --- |
| Proof audit | [Compiled proof dependencies](#compiled-proof-dependencies) |
| Ongoing effects | [Power and conditional control](#power-and-conditional-control), [Order of ongoing effects](#order-of-ongoing-effects), [Whole boards](#whole-boards) |
| Generated boards | [Generated boards](#generated-boards), [Outside the models](#outside-the-models) |
| Interruptions & piles | [Interruptions and differential traces](#interruptions-and-differential-traces), [Hands, targeting and piles](#hands-targeting-and-piles) |
| Rust checks | [Game properties](#game-properties), [Card evidence](#card-evidence) |

## Compiled proof dependencies

`proofs_rely_only_on_the_standard_axioms` runs
`lake env lean -DwarningAsError=true Audit.lean` in `verification/` to verify
that every theorem under `Sorcery/` depends only on `propext`,
`Classical.choice` and `Quot.sound` (rejecting local axioms even when unused).
Correspondence with Rust still depends on the differential comparisons below.

## Power and conditional control

[PowerControl](Sorcery/PowerControl.lean) separates pre-bonus controller from
final controller, modeling nonnegative power, additive nearby bonuses, and
newest-active Pied Piper selection
([Codex layer example](https://sorcerytcg.com/codex/aa624e74-7c3e-4622-8471-03e05b576c52)).
`feedback_classification` proves that reading the final controller can yield
zero or two fixed points, whereas the ordered rule has a unique result.

The [compiler check](../codegen/analysis/interactions/power_control.rs) extracts
allied power and power-limited control grants from typed terms and requires the
bonus and threshold that [PowerControlTrace](traces/PowerControlTrace.lean) uses.
That trace reproduces the 54 rows in
[power-control.txt](fixtures/power-control.txt) tested by Rust in both entry
orders. [PowerRemovalTrace](traces/PowerRemovalTrace.lean) and
[power-removal.txt](fixtures/power-removal.txt) check all source-removal orders
(326 prefixes per row) against storage compaction; Rust separately tests
simultaneous Boneyard entry. Assumes source eligibility, geometry and type
filtering are already resolved.

## Order of ongoing effects

`codegen --layer-rules` exports every layered write with its inputs.
[LayerOrder](Sorcery/LayerOrder.lean) assigns published Codex layers and places
conditional effects just after the layer they read;
[LayerOrderTrace](traces/LayerOrderTrace.lean) checks six Codex examples and
emits [layer-order.txt](fixtures/layer-order.txt) for effects whose inputs can
change later. `undisturbed_inputs_are_final` proves that any effect with no
finding keeps its inputs under any timestamp order within a layer (within the
projected inputs).

[layer-review.txt](fixtures/layer-review.txt) records a verdict and Rust
scenario for every `review` row (a test fails on any missing verdict):

| Verdict | Rows | Meaning |
| --- | ---: | --- |
| `earlier-layer` | 13 | Earlier effect keeps what it read, per the Codex Bannerman rule. |
| `on-use` | 23 | Checked when a player acts (engine reading). |
| `final-control` | 9 | Follows settled controller: mana, threshold, Land Deed, and a King taken by Pied Piper (extended from the Codex Mesmerism ruling). |
| `cannot-meet` | 4 | No board allows the later effect to alter what the earlier one read. |

Same-layer timestamps, ability add/remove ahead of the affected layer,
entry/exit permissions, and replacement effects are outside this table.

## Whole boards

[Board](Sorcery/Board.lean) computes control, silence, disabling, departure and
power for all ongoing effects at once, without naming cards. `codegen
--board-rules` exports typed rules for 483 of 538 minions, 35 Avatars, 14
artifacts and 7 Auras (checked by four Codex examples).
`ongoing_effects_on_whole_boards` deals 4,000 surface boards of units, carried
and loose artifacts, Auras, Mesmerism and one Mountain Giant footprint, and
compares every unit. It skips boards where a unit moved or left, and the 55
minions whose rules are not typed or that enter disabled.

## Generated boards

Each model enumerates boards and every result allowed by the
[Codex](https://sorcerytcg.com/codex); Rust tries every offered reply and
requires an exact match (no missing or extra results).

| Model | Rules | Compared with the engine |
| --- | --- | --- |
| [Damage](Sorcery/Damage.lean) | Modifiers and redirects, then prevention, active player first | 11,196 boards (22,392 runs across public actions and standalone helpers), 32,352 reply sequences |
| [Fight](Sorcery/Fight.lean) | First strike and Lance, split damage, Lethal, Ward, healing, Critical Strike, Gift of the Raven, leaving combat, attacked sites | 85,440 fights, 9,055,827 reply sequences |
| [DeathReplacement](Sorcery/DeathReplacement.lean) | Ward, Aegis, Lady Iseult, minion lives, sacrifice (checks Aegis → Iseult → own lives) | 6,912 simultaneous deaths |
| [Movement](Sorcery/Movement.lean) | Four-region steps with Airborne, Burrowing, Submerge, Voidwalk, Movement +X | 5,312 units, 424,960 destinations |
| [Cost](Sorcery/Cost.lean) | Additional costs, increases, reductions, affinity | 1,704 boards, 7,824 prices |
| [Projectile](Sorcery/Projectile.lean) | Budget conservation across children, same-region flight, first-hit ties, volleys, Ranged | 83,808 shots |
| [Attachment](Sorcery/Attachment.lean) | Acyclic pickup/drop, simultaneous displacement, cargo co-location, leaving play | 11,508 three-turn sequences |
| [EntryWindow](Sorcery/EntryWindow.lean) | Simultaneous Genesis and site trigger ordering | 140 groups, 1,965 event orders |
| [SummonEntries](Sorcery/SummonEntries.lean) | Sequential entry with child choices, departures, and terminal cancellation | 266 queues |
| [DodgeRoll](Sorcery/DodgeRoll.lean) | Spell escrow through movement, Vaults of Zul and Chains of Prometheus (at-most-one cemetery transfer) | 30 boards, 772 reply sequences |

The [damage harness](../tests/lean/damage.rs) sets Avatar life and maximum to
100 to measure damage without early loss. See [verification limits](limits.md).

### Outside the models

- Individual card text outside the effects above ([Card evidence](#card-evidence) covers those with Rust scenarios).
- Defending-site strikes (Free City is tested in [site_combat.rs](../tests/site_combat.rs)), movement, carrying and fights of oversized units, and connected edges (except Reachability).
- Turn timing for pickup/drop (the carrying comparison uses one operation per turn).
- Damage from effects outside the [damage harness](../tests/lean/damage.rs).
- [World](Sorcery/World.lean), [Effects](Sorcery/Effects.lean) and [RandomTape](Sorcery/RandomTape.lean) model internal storage/replay invariants (proved in Lean, exercised by Rust tests rather than generated boards).

## Interruptions and differential traces

- **[Arrivals](Sorcery/Arrivals.lean)** ([ArrivalTrace](traces/ArrivalTrace.lean), [arrivals.txt](fixtures/arrivals.txt)): Permutation-invariant lone/repeat enemy-arrival flags across 20,736 summon, teleport and forced-movement executions. Assumes enemy/arrival predicates; excludes destination choice and mid-resolution control changes.
- **[FrozenSelection](Sorcery/FrozenSelection.lean)** ([FrozenSelectionTrace](traces/FrozenSelectionTrace.lean), [frozen-selection.txt](fixtures/frozen-selection.txt)): Proves offered pairs are currently eligible members of the initial group not yet consumed; compares offer multisets across 18 windows.
- **[Resolution](Sorcery/Resolution.lean)** ([PriorityTrace](traces/PriorityTrace.lean), [priority.txt](fixtures/priority.txt)): Proves only the head decision can be answered by its seat across all 729 seat assignments in [access.rs](../src/ecs/access.rs) (covers declines without new children).
- **[TriggerOrder](Sorcery/TriggerOrder.lean)**, **[DeathWave](Sorcery/DeathWave.lean)**, **[DeathFlow](Sorcery/DeathFlow.lean)**: Prove queue membership, non-active-first declaration and drain, wave-stack blocking, and single-consumption resumption. Compared via [Trace.lean](traces/Trace.lean) ([triggers.rs](../tests/lean/triggers.rs)) and [DeathTrace.lean](traces/DeathTrace.lean) ([deaths.rs](../tests/lean/deaths.rs)).
- **[DeclaredDraw](Sorcery/DeclaredDraw.lean)** ([DeclaredDrawTrace](traces/DeclaredDrawTrace.lean)): Proves draw-budget conservation, child blocking, and terminal cancellation across 1,792 Vaults/Chains traces.
- **[Observation](Sorcery/Observation.lean)** ([CollectionTrace.lean](traces/CollectionTrace.lean), [collection.rs](../tests/lean/collection.rs)): Proves anonymous hand-back lower bounds and public-view invariance across Collection draws and concealed plays.
- **[World](Sorcery/World.lean)**, **[Effects](Sorcery/Effects.lean)**, **[RandomTape](Sorcery/RandomTape.lean)**: Prove swap-remove ID preservation, instruction/child-return discipline, and seeded tape verification.

Run the trace adapters with:

```sh
cargo test --locked --features ecs-replay --test lean trigger_order death_waves collection_observation
```

Eventual resumption for arbitrary card hooks remains open (requires finite
trigger generation, answered prompts, and no cancellation/game end).

## Hands, targeting and piles

- **[Start](Sorcery/Start.lean)** ([StartTrace](traces/StartTrace.lean)): Ordinary opening home-site and draw rules ([RB26.10 p. 16](../spec/authorities.md#open)), 12 replies across both seats with serialized refusal-equality checks. Excludes overrides and empty piles.
- **[Reveal](Sorcery/Reveal.lean)** ([RevealTrace](traces/RevealTrace.lean), [reveal.txt](fixtures/reveal.txt)): Proves spellbook permutation and ownership preservation for Mother Nature and Lilith across 186 books of 0–3 cards. Excludes interrupted arrivals and illegal destinations.
- **[Reachability](Sorcery/Reachability.lean)** ([ReachabilityTrace](traces/ReachabilityTrace.lean)): Two-step same-region path symmetry and monotonicity across 1,536 boards in all four regions (122,880 Disenchant attempts).
- **[Mulligan](Sorcery/Mulligan.lean)**: Proves pile-length and replacement-order invariants across 3,552 cases, plus opponent-observation invariance under hidden-hand/pile permutations.
- **[Shuffle](Sorcery/Shuffle.lean)**: Proves multiset preservation and compares positions and outgoing seeds across 7 seeds × 21 pile sizes (0–101).

## Game properties

[The property tests](../tests/properties/main.rs) run without Lean: 8,000
generated cases for each of 16 properties plus regression boards (reproduce
with `PROPTEST_RNG_SEED=20261230`). They cover seat-mirrored boards (including
oversized units, cargo, and random outcomes), ID-preserving storage reordering,
and standalone vs. combat strike parity
([standalone damage and strikes](../docs/integration.md#standalone-damage-and-strikes)).

Run `cargo test --locked --test properties every_layer_dependency` to test
every row in [layer-order.txt](fixtures/layer-order.txt) directly. To add a
property, edit [rules.rs](../tests/properties/rules.rs) and register it in
`main.rs`. To survey violations over a time budget:

```sh
SURVEY=60 WITH="Cage of Sidrak + Infusion Factory" cargo test --locked --release --test properties storage -- --nocapture
```

## Card evidence

`python3 verification/evidence.py` validates [clauses.tsv](../spec/clauses.tsv)
against the compiled catalogue, file digests, [cases.tsv](../spec/cases.tsv),
and [actions.tsv](../spec/actions.tsv), and flags card-name leakage in
decision types ([decisions.py](evidence/decisions.py)). Add
`--run --require-engine` to run the replay-enabled Rust suite, require passing
registered scenarios, and verify [codex-review.tsv](../spec/codex.md).

Because `source_sha256` covers the whole file, review every clause naming a
modified source file before updating its digest (`shasum -a 256 <file>`).
Registration and passing scenarios do not prove that every code path implements
a rule.
