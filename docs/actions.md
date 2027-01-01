# Action and operand reference

[Integration guide](integration.md) · [Overview](../README.md)

This reference documents the card-specific `Action` variants, prompt inputs,
and activation operands exposed in `sorcery_engine::game`
([src/actions/types.rs](../src/actions/types.rs)).

## Labelling shared choices

Match each offered action to the input your player needs to supply.
`Observation::choice_purpose` adds context for the current chooser. It is
optional and can gain new variants. Keep a fallback for the underlying input.

| Input | Example |
| --- | --- |
| `ChooseUnit { unit_id }` | For `OrderPursuit { source_id }`, choose the next arrival to pursue. For `OrderHunters { target_id }`, choose the next hunter. |
| `ChooseUnit` or `ChooseEntity { entity_id: None }` | For `AssignTarget { unit_id }`, select an eligible minion or artifact for the indicated ally, or decline for that ally. The spell binds every selection before cast reactions. |
| `OrderPursuit { source_id, target_id }` | Select one hunt when several hunters and arrivals compete, or when a hunt competes with another kind of entry trigger. |
| `ChooseEntityAt { entity_id, at }` | `ExtendFootprint` adds a location. `DestroyAt` chooses where an entity is destroyed. `ProjectileOrigin` identifies the shooter and one of its occupied locations when a square has multiple possible origins. `ResolveSpell` selects one occupied portion. |
| `ChooseMovement { movement }` | `ResolveSpell` selects a line with an origin and direction, or a rotation with an anchor. A direction alone uses `ChooseDirection`. |
| `ChooseProjectileOrigin { sq }` | `ProjectileOrigin` uses this reply for each square where the shooter occupies just one region. The same prompt can offer `ChooseEntityAt` for other squares. |
| `ChoosePlacement { placement }` | The payload specifies a hand or cemetery occurrence, an artifact copy, a footprint or a moving unit. `ReturnFromCemetery { sq }` supplies the fixed square. |
| `ChooseSites { sites }` | `Subset` uses board squares. When an effect summons several minions and the player can't pay for all, it lists the sites whose minions enter. `Permutation` supplies a destination for each source, ordered by anchor, east, north and northeast. |
| `ChooseCost { choice }` | Match `CostChoice` for life, a hand offering, a random discard or completion of the declaration. |
| `ChooseHandCard { choice }` | `HandChoice` identifies a discard, decline, banishment or form change. Equal cards have distinct hand indices. |
| `ChooseRandomOutcome` and `ChooseRandomDiscardKind` | Render `Observation::random` for the chooser. Match each option by its action to the visible list. |
| `ChooseCaster` and `ChooseCast` | The player can choose a caster before a random spell is revealed. Refresh `pending_random_spell` after the first reply. A copied spell may offer `CastDeclaration::KeepTargets`. |

`CardinalDirection` operands name board directions, not directions relative to
the player. East is `sq + 1` and North is `sq + 5`. Seat 0 faces North and
seat 1 faces South. See [board orientation](integration.md#board-orientation).

The player choosing a random outcome may differ from the effect’s controller.
For example, Black Cat can choose a die face on another player’s turn.
`RandomSelection::DieFace` includes the number of sides. Offer only the listed
faces. `OwnSpell` identifies the chooser’s hand slot. `BlindSpell` identifies
an ordinal among eligible spells in another hand. Never resolve a blind
ordinal to a card name or physical hand slot for the chooser. Submit the
matching visible choice index while the request is current.

During a controlled turn, read the resources of `Decision::seat()` through
the authorized viewer's `controlled` observation. Authenticate that viewer
on every submission. A private look can open after a payment. For example,
Clairvoyant first banishes a cemetery occurrence, then shows the acting
seat's top spell in `known_spellbook` before asking `ChooseBottom`.

The [optional tournament opening](integration.md#optional-tournament-rules)
uses the same `ChooseDeck` and `ChooseBottom` replies as Seer. The second
seat chooses before the first turn, independently of who replied to the last
mulligan. A declined look reveals nothing.

For trusted analysis, call `state.choice_purpose(action)` or
`state.pending_choice_source(seat, action)` on the position **before**
applying the action. Source attribution covers selected live prompts,
including declared draws. An unattributed or suspended reply returns
`None`. Use the issued decision to validate a delayed reply.

## Declaring a spell

Use the exact reply supplied by the current decision. Hand indices are
positions in the current hand and can shift after casts, discards or draws.
When a spell chooses a recipient without targeting it, cast reactions can
resolve first; refresh offers and match `ChoicePurpose::ResolveSpell`
(`ChooseUnit`, `ChooseEntityAt`, `ChooseSquare`, `ChooseCemeteryCard`,
`ChooseWard`, `ChooseDirection`, `ChooseMovement`).

For simultaneous entries, `OrderPassiveEntry` sets continuous-effect order,
followed by `OrderGenesis`, `OrderEntryKeyword` (Ward, Stealth or Lance),
`OrderGrantedGenesis`, `OrderSummonSite`,
`OrderSummonAura` or a hunt (`OrderPursuit` / `Pursue`). The non-active
player orders and resolves their own events first. Movement steps that
trigger multiple abilities reuse `OrderSummonSite` and `OrderSummonAura`
(using `granted: true` for granted abilities vs `false` for printed ones).
Multi-step route declarations (such as Loot Goblin's Genesis) use
`ChooseSquare` (surface) or `ChooseStep` (other regions) before movement begins.

The anchor of an oversized unit can be over a void while its other parts are at
sites. Its step then ends in `Void` if those parts are on the surface, and in
`Underground` if they are below it, even below water. `Unit::region` says the
same.

## Wake choices

Read sleep status with `unit.is_asleep()`. Trusted state builders can call
`unit.wake()` to clear sleep. Apply sleep effects through the engine so each
application has a fresh identity.

Match `Action::ChooseWake { unit_id, wake }` in the visible list. The unit
ID identifies the sleeper. Show the player both offered alternatives.
Declining leaves it asleep. Accepting may open a separate spellbook search
for that player. Refresh the decision before showing any search results.

## Shared actions

Import the [action vocabulary](../src/actions/types.rs) from
`sorcery_engine::game`.

Match the operation and its source. For example, `Action::PullApart` identifies
a partial row or column by the square where the gap opens and the direction
the occupied run moves. Import `PullApartSource` from `sorcery_engine::game`.

| Source | What happens at the gap |
| --- | --- |
| `PullApartSource::Avatar` | The acting avatar pays its printed cost. Lavamancer creates Rubble and damages nearby minions. |
| `PullApartSource::Site { hand_idx, copy_from: None }` | The player places the site, for example Rift Valley. |
| `PullApartSource::Site { hand_idx, copy_from: Some(sq) }` | The player places a copy, for example Mirror Realm copying Rift Valley. The source square refers to the board before the shift. |

A missing hand index means the atlas top. Keep blind atlas choices inside
the session. Use `Action::PlaySiteCopy` for copies that do not split a row
or column.

## Activations and payments

`Action::ActivateAbility { source_id, ability }` binds the source to the
typed input. A source can be a unit or an artifact. Use `Action::activate`
when constructing an expected action for a trusted test.

| Activation | What the operands mean |
| --- | --- |
| `Aim(direction)` | A direction for the activating unit or its equipment. The source determines range, damage and costs. |
| `Discard { hand_idx }` | Discard the chosen occurrence from the acting seat’s hand. |
| `BanishFromCemetery { owner, index }` | Banish a card from that physical cemetery. Available piles reflect control and protection. |
| `BanishAt { owner, index, at }` | Pay from the indicated physical cemetery and resolve at the chosen square and region. Ward can block the effect after payment. |
| `LaunchAt { helper_id, sq, cost, index }` | The allied helper to tap, the destination and the payment. `LaunchCost::Discard` indexes the acting seat's hand. `Banish { owner }` indexes that cemetery. |
| `SacrificeToSummon { from, index }` | The acting seat’s hand or the pile returned by `effective_cemetery_owner(seat)`. The source unit pays the sacrifice. |
| `FreeCaptive { unit_id, restraint }` | Release only the selected restraint on this captive. |
| `Push { pusher_id, direction }` | The artifact supplies the movement rule and the pusher pays the tap cost. |
| `WithUnit { unit_id, target_id }` | Choose the unit to tap and the entity it acts on. Siege Ballista and Battering Ram use this in place of a printed slot. |
| `UnitAt { unit_id, at }` | Choose a specific occupied portion of a unit. Preserve the full location, including region. |
| `Printed { slot, target_sq, target_unit }` | A source's printed ability and its optional square and entity targets. Keep the slot opaque. |

If you implement `ScriptRegistry::unit_ability`, wrap existing target-based
callbacks in `UnitAbility::Targeted`. Use `UnitAbility::Explicit` to enumerate
typed activations and receive the selected input in the resolver. The
engine checks the same offers before applying the input. Forward
`UnitAbility::Catalog` unchanged when wrapping the built-in registry.
Its rule carries both the offer and the resolution operands, including
the continuation for a pending damage decision. The registry
controls the once-per-turn limit. A delegating registry should also
forward `native_deathrite` and `native_end_of_turn` so choices, movement
and damage prevention resume with the active registry and trace. The
corresponding synchronous hooks remain available to direct callers.
Keep private details out of player-facing operands.

When several abilities trigger at the end of a turn, submit an offered
`OrderEndTrigger` and refresh the decision. For a site's ability, the choice
is `OrderEndSiteTrigger` with the site's square. An ability may ask for a
`ChooseUnit`, a `ChooseEntity`, or a `ChooseStep`. A missing step destination
declines the move. For `ChooseOptional` with `OptionalEffect::Trigger`,
`source_id` identifies the unit and `accept` applies or declines the whole
effect. A later trigger can disappear if its source leaves the realm.

For explicit spells, `Action::cast` takes a `CastSource`, caster, optional
origin and target. `BanishForCopy { owner, index }` banishes the physical
card before casting a temporary copy. For placement at a granting
artifact, use `SpellbookTop(TopCast::AtArtifact { artifact_id })`.
`Action::discard(index)` constructs a hand discard in a pending prompt.

For damage resolution, each player applies their own modifiers (active player
first) via `ChooseDamageModifier { unit_id, modifier }` and
`ChooseDamageRedirect` (see `observation.damage_redirect`), followed by
prevention (`PreventionKind::Printed` / `Bearer`, `DamagePrevention::ReturnArtifact`,
`DamageRedirect::Granted`). Refresh the decision after each reply; damage
choices can interrupt spells, reveals, arrivals or strikes.

For site abilities, match `Action::ActivateSite { sq, target }` against the
effective site at `sq` (`SiteTarget::Site`, `Destination`, `Offering`,
`Move { unit_id, dest }`, `Unit(unit_id)`, or `Step { unit_id, dest }`).
Multi-origin step pulls use `ChooseStepOrigin { unit_id, from, dest }`.
Volleys use `ChooseDirection` and `ChooseProjectileHit`; refresh after every
choice, prevention and deathrite.

Combat spells use `CastResponse { source, caster_id, target }`
(`ResponseTarget::AttackedAlly` before defence, `Defender(unit_id)` after),
with `Evade { dest }` (`None` to decline). For trusted analysis, call
`game::offered_spell(state, seat, action)` to identify an offered response
spell.
