import Std

/-!
A whole board under every ongoing effect at once, from the Codex entry
"Ordering Ongoing Effects". No card is named here: each permanent carries the
typed rules that the compiler exports for its card. Every square has a site
without abilities, some of them water, and every permanent is on the surface.
-/
namespace Sorcery.Board

inductive Kind | minion | avatar | artifact | aura
  deriving Repr, DecidableEq

/-- Where an effect reaches, measured from whoever has it. -/
inductive Area | realm | nearby | outerRows | here | bearer | self
  deriving Repr, DecidableEq

/-- Who an effect applies to. No types means any type. -/
structure Selector where
  area : Area
  allied : Bool := false
  other : Bool := false
  /-- Avatars are left out. -/
  minions : Bool := false
  types : List String := []
  element : Option String := none
  ordinary : Bool := false
  /-- Artifacts are affected as well as units, or instead of them. -/
  artifacts : Bool := false
  units : Bool := true
  deriving Repr, DecidableEq

inductive Effect
  | silence
  | disable
  /-- With a limit, only units of at most that power. -/
  | control (limit : Option Int)
  | power (amount : Int)
  /-- One power for each minion here of these types. -/
  | powerForEach (types : List String)
  /-- One power for each element of the unit that gets it. -/
  | powerPerElement
  deriving Repr, DecidableEq

structure Rule where
  effect : Effect
  who : Selector
  /-- Only while no enemy is here. -/
  uncontested : Bool := false
  /-- An artifact gives the ability to its bearer. -/
  lent : Bool := false
  /-- Only an Ordinary bearer has the ability. -/
  ordinaryBearer : Bool := false
  /-- Waterbound applies while its source is off water (`true`), and Landbound
      while it is off land. Both persist while the source is disabled. -/
  off : Option Bool := none
  deriving Repr, DecidableEq

structure Card where
  name : String
  kind : Kind
  attack : Int
  defence : Int
  types : List String
  /-- The types come from an ability, so silence removes them. -/
  typesFromAbility : Bool := false
  elements : List String := []
  ordinary : Bool := false
  rules : List Rule
  deriving Repr, DecidableEq

/-- `time` is when the permanent entered. It also identifies the permanent.
    Oversized units and Auras have several squares. -/
structure Permanent where
  time : Nat
  owner : Bool
  squares : List (Nat × Nat)
  /-- Who carries this artifact. -/
  bearer : Option Nat := none
  card : Card
  deriving Repr, DecidableEq

/-- A spell gave the unit that entered at `unit` to a player. -/
structure Gift where
  time : Nat
  unit : Nat
  player : Bool
  deriving Repr, DecidableEq

/-- Both lists are in order of time, and no time occurs twice. -/
structure Board where
  permanents : List Permanent
  gifts : List Gift
  water : List (Nat × Nat) := []

structure View where
  controller : Bool
  silenced : Bool
  disabled : Bool
  attack : Int
  defence : Int
  deriving Repr, DecidableEq

def Permanent.unit (p : Permanent) : Bool := p.card.kind == .minion || p.card.kind == .avatar

def Board.units (b : Board) : List Permanent := b.permanents.filter (·.unit)

/-- `rule` as an ability of `source`. The card of `giver` has the text. -/
structure Ability where
  giver : Permanent
  source : Permanent
  rule : Rule
  deriving Repr, DecidableEq

/-- Every ability on the board, in order of entry. An artifact without a bearer
    lends nothing. Nothing changes where a permanent is, so an ability that asks
    for the terrain is either there from the start or never. -/
def Board.abilities (b : Board) : List Ability :=
  b.permanents.bind fun giver => giver.card.rules.filterMap fun rule =>
    if rule.off.any fun water => giver.squares.any (b.water.contains · == water) then none else
    if rule.lent then
      (b.units.find? (some ·.time == giver.bearer)).bind fun bearer =>
        if rule.ordinaryBearer && !bearer.card.ordinary then none else some ⟨giver, bearer, rule⟩
    else some ⟨giver, giver, rule⟩

/-- The nine squares around a square, itself included. -/
def near (a b : Nat × Nat) : Bool :=
  a.1 ≤ b.1 + 1 && b.1 ≤ a.1 + 1 && a.2 ≤ b.2 + 1 && b.2 ≤ a.2 + 1

def meet (relation : Nat × Nat → Nat × Nat → Bool) (a b : Permanent) : Bool :=
  a.squares.any fun x => b.squares.any (relation x)

/-- Whether an effect of `source` applies to `target`. Nobody controls an
    artifact without a bearer, so it has no allies. -/
def Selector.selects (s : Selector) (types : Permanent → List String) (controller : Permanent → Option Bool)
    (source target : Permanent) : Bool :=
  (match target.card.kind with
    | .minion => s.units
    | .avatar => s.units && !s.minions
    | .artifact => s.artifacts
    | .aura => false)
    && !(s.other && source.time == target.time)
    && (!s.allied || ((controller source).isSome && controller source == controller target))
    && (s.types.isEmpty || s.types.any (types target).contains)
    && s.element.all target.card.elements.contains
    && (!s.ordinary || target.card.ordinary)
    && match s.area with
      | .realm => true
      | .nearby => meet near source target
      | .outerRows => target.squares.any fun square => square.2 == 0 || square.2 == 3
      | .here => meet (· == ·) source target
      | .bearer => source.bearer == some target.time
      | .self => source.time == target.time

/-! ### Layer 3: silence and disabling -/

/-- The permanents that lost their abilities so far. -/
structure Gone where
  silenced : List Nat := []
  disabled : List Nat := []

def Gone.has (gone : Gone) (p : Permanent) : Bool :=
  gone.silenced.contains p.time || gone.disabled.contains p.time

/-- Silence removes printed abilities, so a bearer keeps what an artifact lends.
    A disabled minion has no abilities at all, except those that persist. -/
def Gone.allows (gone : Gone) (a : Ability) : Bool :=
  !gone.silenced.contains a.giver.time
    && (a.rule.off.isSome || !(gone.disabled.contains a.giver.time || gone.disabled.contains a.source.time))

def Ability.removes (a : Ability) : Bool := a.rule.effect == .silence || a.rule.effect == .disable

/-- No layer 3 effect asks who controls anything. -/
def Ability.strips (a : Ability) (target : Permanent) : Bool :=
  a.removes && a.rule.who.selects (·.card.types) (fun _ => none) a.source target

/-- An effect that would remove an ability applies before it. When two would
    remove each other, the older one applies first. -/
def Ability.precedes (a b : Ability) : Bool := a.strips b.giver && !b.strips a.giver

def Ability.strip (b : Board) (a : Ability) (gone : Gone) : Gone :=
  let hit := (b.permanents.filter a.strips).map (·.time)
  if a.rule.effect == .silence then { gone with silenced := gone.silenced ++ hit }
  else { gone with disabled := gone.disabled ++ hit }

/-- Apply the waiting effects, at most `n` of them. -/
def settle (b : Board) : Nat → List Ability → Gone → Gone
  | 0, _, gone => gone
  | n + 1, waiting, gone =>
    let waiting := waiting.filter gone.allows
    match waiting.find? (fun a => !waiting.any (·.precedes a)) <|> waiting.head? with
    | none => gone
    | some first => settle b n (waiting.erase first) (first.strip b gone)

/-- A board after layer 3. -/
structure Quiet extends Board where
  gone : Gone

def quieten (b : Board) : Quiet :=
  let removers := b.abilities.filter (·.removes)
  { b with gone := settle b removers.length removers {} }

/-- The abilities that are left. -/
def active (b : Quiet) : List Ability := b.abilities.filter b.gone.allows

def types (b : Quiet) (p : Permanent) : List String :=
  if p.card.typesFromAbility && b.gone.has p then [] else p.card.types

/-! ### Layer 4: control -/

def Ability.controls (a : Ability) : Bool := a.rule.effect == .control none

inductive Control
  | ability (ability : Ability)
  | gift (unit : Nat) (player : Bool)

/-- Layer 4 in order of time. An ability depends on who controls its source, so
    a gift of the source comes before the ability however late it was. -/
def controls (b : Quiet) : List Control :=
  let sources := (active b).filter (·.controls)
  let last := (b.permanents.map (·.time) ++ b.gifts.map (·.time)).foldl max 0
  (List.range (last + 1)).bind fun now =>
    let gifts := b.gifts.filter fun g =>
      match sources.find? (·.source.time == g.unit) with
      | some a => if a.source.time < g.time then a.source.time == now else g.time == now
      | none => g.time == now
    gifts.map (fun g => .gift g.unit g.player) ++ (sources.filter (·.source.time == now)).map .ability

/-- The units and Auras that player 1 controls. -/
abbrev Side := List Nat

/-- Whoever controls the bearer controls the artifact. -/
def Side.of (side : Side) (p : Permanent) : Option Bool :=
  if p.card.kind == .artifact then p.bearer.map side.contains else some (side.contains p.time)

def Side.give (side : Side) (units : List Nat) (player : Bool) : Side :=
  let rest := side.filter (!units.contains ·)
  if player then rest ++ units else rest

/-- Apply layer 4 to everyone outside `held`. -/
def takeControl (b : Quiet) (held : List Nat) (start : Side) : Side :=
  (controls b).foldl (init := start) fun side change =>
    let (taken, player) : List Nat × Bool := match change with
      | .gift unit player => ([unit], player)
      | .ability a =>
          ((b.units.filter (a.rule.who.selects (types b) side.of a.source)).map (·.time), side.contains a.source.time)
    side.give (taken.filter (!held.contains ·)) player

/-- Who controls each unit when power is worked out. -/
def beforePower (b : Quiet) : Side :=
  takeControl b [] ((b.permanents.filter (·.owner)).map (·.time))

/-! ### Layer 6: power -/

def Ability.contested (b : Quiet) (side : Side) (a : Ability) : Bool :=
  b.units.any fun u => meet (· == ·) a.source u && side.of u != side.of a.source

def Ability.bonus (b : Quiet) (side : Side) (a : Ability) (u : Permanent) : Int :=
  if !a.rule.who.selects (types b) side.of a.source u || (a.rule.uncontested && a.contested b side) then 0
  else match a.rule.effect with
    | .power amount => amount
    | .powerPerElement => u.card.elements.length
    | .powerForEach wanted =>
        (b.units.filter fun v =>
          { area := .here, minions := true, types := wanted : Selector }.selects (types b) side.of a.source v).length
    | _ => 0

/-- Power is never below zero. -/
def stats (b : Quiet) (side : Side) (u : Permanent) : Int × Int :=
  let bonus := (active b).foldl (init := (0 : Int)) fun sum a => sum + a.bonus b side u
  (max 0 (u.card.attack + bonus), max 0 (u.card.defence + bonus))

/-- Split power counts as the average, rounded down. -/
def power (b : Quiet) (side : Side) (u : Permanent) : Int := ((stats b side u).1 + (stats b side u).2) / 2

/-- Control that reads power waits until just after layer 6. The second result
    lists the units that it holds. Power keeps the sides from before. -/
def controlByPower (b : Quiet) (before : Side) : Side × List Nat :=
  (active b).foldl (init := (before, [])) fun (side, held) a =>
    match a.rule.effect with
    | .control (some limit) =>
        let taken := (b.units.filter fun u =>
          a.rule.who.selects (types b) side.of a.source u && power b before u ≤ limit).map (·.time)
        (side.give taken (side.contains a.source.time), held ++ taken)
    | _ => (side, held)

/-- Our reading, which no published text confirms: when control by power moves
    the source of another control ability, that ability follows him. Units held
    by power stay, and power is not worked out again. -/
def finalSides (b : Quiet) (before : Side) : Side :=
  let (side, held) := controlByPower b before
  takeControl b held side

def view (b : Board) : List View :=
  let b := quieten b
  let before := beforePower b
  let side := finalSides b before
  b.units.map fun u =>
    let (attack, defence) := stats b before u
    ⟨side.contains u.time, b.gone.silenced.contains u.time, b.gone.disabled.contains u.time, attack, defence⟩

/-! ### Laws -/

/-- Without rules, every unit keeps its own power. -/
theorem no_rules_change_no_power (b : Quiet) (side : Side) (plain : ∀ p ∈ b.permanents, p.card.rules = [])
    (u : Permanent) : stats b side u = (max 0 u.card.attack, max 0 u.card.defence) := by
  have none (l : List Permanent) (h : ∀ p ∈ l, p.card.rules = []) (f : Permanent → Rule → Option Ability) :
      (l.bind fun p => p.card.rules.filterMap (f p)) = [] := by
    induction l with
    | nil => rfl
    | cons p l ih => simp [List.bind_cons, h p (by simp), ih (fun q hq => h q (by simp [hq]))]
  have quiet : active b = [] := by
    unfold active Board.abilities
    rw [none _ plain]
    rfl
  simp [stats, quiet]

/-- A silenced permanent keeps no printed ability. -/
theorem silenced_loses_its_abilities (b : Quiet) (a : Ability) (gone : a.giver.time ∈ b.gone.silenced) :
    a ∉ active b := by
  simp [active, List.mem_filter, Gone.allows, gone]

/-- A disabled minion uses neither its own abilities nor those it was lent,
    unless they persist. -/
theorem disabled_loses_its_abilities (b : Quiet) (a : Ability) (gone : a.source.time ∈ b.gone.disabled)
    (ends : a.rule.off = none) : a ∉ active b := by
  simp [active, List.mem_filter, Gone.allows, gone, ends]

/-! The worked examples in the Codex, with our cards spelled out. -/
section Published

private def everyone : Selector := { area := .realm, minions := true }
private def plain (name : String) (power : Int) (types : List String) (rules : List Rule) : Card :=
  { name, kind := .minion, attack := power, defence := power, types, rules }
private def piper := plain "Pied Piper of Hameln" 2 ["Mortal"] [{ effect := .control (some 1), who := everyone }]
private def king := plain "King of the Realm" 3 ["Mortal"]
  [{ effect := .power 1, who := { everyone with other := true, types := ["Mortal"] } },
   { effect := .control none, who := { everyone with types := ["Mortal"] } }]
private def bannerman := plain "House Arn Bannerman" 2 ["Mortal"]
  [{ effect := .power 1, who := { area := .nearby, allied := true, other := true } }]
private def soldier := plain "Foot Soldier" 1 ["Mortal"] []
private def skeleton := plain "Skeleton" 1 ["Undead"] []
private def sisters := plain "Sisters of Silence" 1 ["Mortal"]
  [{ effect := .silence, who := { area := .nearby, other := true, minions := true } }]
private def shield : Card :=
  { name := "Sword and Shield", kind := .artifact, attack := 0, defence := 0, types := [],
    rules := [{ effect := .power 2, who := { area := .bearer } }] }
private def silence : Card :=
  { name := "Silence", kind := .aura, attack := 0, defence := 0, types := [],
    rules := [{ effect := .silence, who := { area := .here, minions := true } }] }

private def at_ (time : Nat) (owner : Bool) (card : Card) (bearer : Option Nat := none) (x : Nat := 2) : Permanent :=
  { time, owner, squares := [(x, 1)], bearer, card }
private def board (permanents : List Permanent) (gifts : List Gift := []) : List (Bool × Int) :=
  (view { permanents, gifts }).map fun v => (v.controller, v.attack)

/-- "The Foot Soldier's power will be 1+2=3, so you keep control." -/
example : board [at_ 0 false soldier, at_ 1 false shield (some 0), at_ 2 true piper] = [(false, 3), (true, 2)] := by
  decide

/-- "You gain control of my Skeleton after layer 6, but it stays at 1 power." -/
example : board [at_ 0 true piper, at_ 1 true bannerman, at_ 2 false skeleton] = [(true, 3), (true, 2), (true, 1)] := by
  decide

/-- Mesmerism on a King who was there first takes his subjects too. -/
example : board [at_ 0 false king, at_ 1 true soldier] [⟨2, 0, true⟩] = [(true, 3), (true, 2)] := by decide

/-- Two Kings apply in order of entry, so the first one rules. -/
example : board [at_ 0 false king, at_ 1 true king, at_ 2 true soldier] = [(false, 4), (false, 4), (false, 3)] := by
  decide

/-- The Smokestacks example, with minions: the older of two that silence each
    other wins. -/
example : (view { permanents := [at_ 0 false sisters, at_ 1 true sisters], gifts := [] }).map (·.silenced) = [false, true] := by decide

/-- "If an effect would remove an ability, it does so before that ability's
    layer." The Sisters cannot silence the Aura, so it applies first even when
    it is newer, and the soldier next to them keeps his abilities. -/
example : (view { permanents := [at_ 0 false sisters, at_ 1 true soldier none 3, at_ 2 true silence], gifts := [] }).map (·.silenced)
    = [true, false] := by decide

end Published

end Sorcery.Board
