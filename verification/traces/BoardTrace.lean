import Sorcery.Board

/-! Read `codegen --board-rules`, an empty line, and one board on each line.
Print the controller, silence, disabling and power of every unit. A board is a
list of events in order of time. `u/OWNER/SQUARE/CARD` enters a unit or an Aura
whose first square is SQUARE. `a/UNIT/SQUARE/CARD` enters an artifact that the
unit from event UNIT carries, or nobody when UNIT is `-`. `g/UNIT/PLAYER` gives
that unit to a player. -/

open Sorcery.Board

private def number (s : String) : Except String Nat :=
  s.toNat?.elim (.error s!"invalid number {s}") .ok

private def listed (s : String) : List String := (s.splitOn "+").filter (· != "")

private def parseRule (s : String) : Except String Rule := do
  let [effect, amount, area, flags, types, element] := s.splitOn ":" | throw s!"invalid rule {s}"
  let area ← match area with
    | "Realm" => pure Area.realm
    | "Nearby" => pure Area.nearby
    | "OuterRowSites" => pure Area.outerRows
    | "Here" => pure Area.here
    | "Bearer" => pure Area.bearer
    | "Self" => pure Area.self
    | _ => throw s!"unknown area {area}"
  -- Lean reads "-" as the number 0, so test for it first.
  let amount ← if amount == "-" then pure none else
    amount.toInt?.elim (throw s!"invalid amount {s}") (pure ∘ some)
  let effect ← match effect, amount with
    | "silence", none => pure Effect.silence
    | "disable", none => pure Effect.disable
    | "control", limit => pure (Effect.control limit)
    | "power", some n => pure (Effect.power n)
    | "power-per-element", none => pure Effect.powerPerElement
    | "power-for-each-Mortal", none => pure (Effect.powerForEach ["Mortal"])
    | _, _ => throw s!"unknown effect {s}"
  let flags := listed flags
  let known := ["allied", "other", "minions", "ordinary", "artifacts", "sites", "uncontested", "lent", "ordinary-bearer",
    "off-water", "off-land"]
  if let some flag := flags.find? (!known.contains ·) then throw s!"unknown flag {flag}"
  let has := flags.contains
  return {
    effect
    who := {
      area
      allied := has "allied"
      other := has "other"
      minions := has "minions"
      types := listed types
      element := (listed element).head?
      ordinary := has "ordinary"
      artifacts := has "artifacts"
      -- An effect that names artifacts or sites reaches units only if it names them too.
      units := has "minions" || !(has "artifacts" || has "sites")
    }
    uncontested := has "uncontested"
    lent := has "lent"
    ordinaryBearer := has "ordinary-bearer"
    off := if has "off-water" then some true else if has "off-land" then some false else none
  }

/-- A card, and how many squares wide and high it is. -/
private def parseCard (line : String) : Except String (Card × Nat) := do
  let [name, kind, attack, defence, own, types, elements, rarity, size, rules] := line.splitOn "\t"
    | throw s!"invalid card {line}"
  let kind ← match kind with
    | "Minion" => pure Kind.minion
    | "Avatar" => pure Kind.avatar
    | "Artifact" => pure Kind.artifact
    | "Aura" => pure Kind.aura
    | _ => throw s!"unknown kind {kind}"
  let rules ← ((rules.splitOn " ").filter (· != "")).mapM parseRule
  return ({
    name, kind, attack := ← number attack, defence := ← number defence, types := listed types
    typesFromAbility := own == "ability", elements := listed elements, ordinary := rarity == "Ordinary", rules
  }, ← number size)

private def area (sq size : Nat) : List (Nat × Nat) :=
  (List.range size).bind fun y => (List.range size).map fun x => (sq % 5 + x, sq / 5 + y)

/-- The harness puts a Stream on every fourth square. -/
private def streams : List (Nat × Nat) :=
  ((List.range 20).filter (· % 4 == 2)).map fun sq => (sq % 5, sq / 5)

private def parseBoard (cards : Array (Card × Nat)) (line : String) : Except String Board := do
  let mut permanents := []
  let mut gifts := []
  for (time, event) in (line.splitOn " ").enum do
    match event.splitOn "/" with
    | ["u", owner, sq, card] =>
      let some (card, size) := cards[← number card]? | throw s!"unknown card {card}"
      permanents := { time, owner := owner == "1", squares := area (← number sq) size, card } :: permanents
    | ["a", unit, sq, card] =>
      let some (card, size) := cards[← number card]? | throw s!"unknown card {card}"
      let bearer ← if unit == "-" then pure none else some <$> number unit
      permanents := { time, owner := false, squares := area (← number sq) size, bearer, card } :: permanents
    | ["g", unit, player] => gifts := ⟨time, ← number unit, player == "1"⟩ :: gifts
    | _ => throw s!"invalid event {event}"
  return ⟨permanents.reverse, gifts.reverse, streams⟩

private def show_ (v : View) : String :=
  s!"{v.controller.toNat}/{v.silenced.toNat}/{v.disabled.toNat}/{v.attack}/{v.defence}"

def main : IO UInt32 := do
  let input ← IO.getStdin
  let read := do return (← input.getLine).dropRightWhile (· == '\n')
  let mut cards := #[]
  let mut line ← read
  while line != "" do
    cards := cards.push (← IO.ofExcept (parseCard line))
    line ← read
  line ← read
  while line != "" do
    let board ← IO.ofExcept (parseBoard cards line)
    IO.println (" ".intercalate ((view board).map show_))
    line ← read
  return 0
