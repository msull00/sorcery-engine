//! Deals random games from the whole catalogue and shrinks the ones that break
//! a property. The properties are in `main.rs`.
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestCaseError, TestError, TestRunner};
use sorcery_engine::StaticScriptRegistry;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, CardType, card_by_name};
use sorcery_engine::effects::summon_token;
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, check_state_based_with, create_game_in_format};
use sorcery_engine::ecs::geometry::{Footprint, locations, occupies};
use sorcery_engine::ecs::query::{View, validate_world};
use sorcery_engine::grid::{GRID_H, GRID_W, NUM_SQUARES, Region, sq_of, xy_of};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit};
use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Why a property does not hold.
pub type Verdict = Result<(), String>;

pub static CARDS: LazyLock<StaticScriptRegistry> = LazyLock::new(StaticScriptRegistry::build);

/// Pieces crowd these squares so that they affect one another.
const SQUARES: [u8; 6] = [6, 7, 8, 11, 12, 13];

struct Catalogue {
    pieces: Vec<CardId>,
    spells: Vec<CardId>,
    avatars: Vec<CardId>,
}

static CATALOGUE: LazyLock<Catalogue> = LazyLock::new(|| {
    let all: Vec<CardId> = (0..).map_while(|index: usize| CardId::try_from(index).ok()).collect();
    let pick = |keep: &dyn Fn(CardId) -> bool| all.iter().copied().filter(|&card| keep(card)).collect::<Vec<_>>();
    let kind = |card: CardId| card.def().card_type;
    Catalogue {
        pieces: pick(&|card| matches!(kind(card), CardType::Minion | CardType::Artifact | CardType::Site)),
        spells: pick(&|card| kind(card) != CardType::Avatar && !card.def().is_token),
        avatars: pick(&|card| kind(card) == CardType::Avatar),
    }
});

#[derive(Clone, Debug)]
pub struct Piece {
    pub card: CardId,
    pub owner: u8,
    pub sq: u8,
    pub dying: bool,
    pub tapped: bool,
    pub carried: bool,
    pub fresh: bool,
}

#[derive(Clone, Debug)]
pub struct Scenario {
    pub avatars: [CardId; 2],
    pub active: u8,
    pub pieces: Vec<Piece>,
    pub hands: [Vec<CardId>; 2],
    pub choices: Vec<u16>,
    pub order: u64,
}

fn deal() -> impl Strategy<Value = Scenario> {
    // Shrinking removes cards. It never swaps one card for another.
    let card = |pool: &'static [CardId]| prop::sample::select(pool).no_shrink();
    let piece = (card(&CATALOGUE.pieces), 0u8..2, prop::sample::select(&SQUARES[..]).no_shrink(), any::<[bool; 4]>()).prop_map(
        |(card, owner, sq, [dying, tapped, carried, fresh])| Piece {
            card, owner, sq, dying, tapped, carried, fresh,
        },
    );
    let hand = move || prop::collection::vec(card(&CATALOGUE.spells), 0..4);
    let avatar = move || prop_oneof![Just(card_by_name("Sorcerer").unwrap()), card(&CATALOGUE.avatars)];
    (
        [avatar(), avatar()], 0u8..2, prop::collection::vec(piece, 8..24), [hand(), hand()],
        prop::collection::vec(any::<u16>(), 0..10), any::<u64>().no_shrink(),
    ).prop_map(|(avatars, active, pieces, hands, choices, order)| Scenario { avatars, active, pieces, hands, choices, order })
}

impl Scenario {
    pub fn cards(&self) -> Vec<&'static str> {
        let avatars = self.avatars.iter().filter(|card| card.def().name != "Sorcerer");
        let mut cards: Vec<_> = avatars
            .chain(self.pieces.iter().map(|piece| &piece.card))
            .chain(self.hands.iter().flatten())
            .map(|card| card.def().name)
            .collect();
        cards.sort_unstable();
        cards
    }

    pub fn describe(&self) -> String {
        let mut out = format!("player {} active, order {}, choices {:?}", self.active, self.order, self.choices);
        for (player, avatar) in self.avatars.iter().enumerate().filter(|(_, card)| card.def().name != "Sorcerer") {
            out += &format!("\n  player {player} is {}", avatar.def().name);
        }
        for piece in &self.pieces {
            let flags = [(piece.dying, "dying"), (piece.tapped, "tapped"), (piece.carried, "carried"), (piece.fresh, "summoned this turn")];
            let flags: String = flags.iter().filter(|flag| flag.0).map(|flag| format!(", {}", flag.1)).collect();
            out += &format!("\n  {} of player {} at {}{flags}", piece.card.def().name, piece.owner, piece.sq);
        }
        for (player, hand) in self.hands.iter().enumerate() {
            for card in hand { out += &format!("\n  {} in player {player}'s hand", card.def().name); }
        }
        out
    }

    pub fn build(&self) -> GameState {
        self.build_for(None)
    }

    pub fn mirrored(&self, original: &GameState) -> GameState {
        let mut other = self.clone();
        other.active = 1 - self.active;
        other.avatars.swap(0, 1);
        other.hands.swap(0, 1);
        for piece in &mut other.pieces {
            piece.owner = 1 - piece.owner;
        }
        other.build_for(Some(original))
    }

    fn build_for(&self, original: Option<&GameState>) -> GameState {
        let card = |name| card_by_name(name).unwrap();
        let deck = |avatar| DeckSpec { avatar, atlas: vec![], spellbook: vec![], collection: vec![] };
        let mut state = create_game_in_format(self.avatars.map(deck), 1, self.active, GameFormat::Constructed);
        if let Some(original) = original {
            // Setup randomness belongs to the mirrored position. In particular,
            // two Harbingers receive their own original sets of squares.
            state.harbinger_squares = [1, 0].map(|seat|
                original.harbinger_squares[seat].reverse_bits() >> (u32::BITS - NUM_SQUARES as u32));
        }
        state.phase = Phase::Main;
        state.turn = 5;
        // Each player has sites of every element.
        for sq in 0..20u8 {
            // The realm looks the same from both sides.
            let name = ["Spire", "Valley", "Stream", "Wasteland"][usize::from(sq.min(19 - sq) % 4)];
            state.sites[usize::from(sq)] = Some(Site::played(card(name), u8::from(sq >= 10), sq));
        }
        for (player, sq) in [(0u8, 2), (1, 17)] {
            let seat = usize::from(player);
            let slot = state.unit_index(state.players[seat].avatar_unit_id).unwrap();
            state.units[slot].sq = sq;
            state.players[seat].hand = self.hands[seat].clone();
            state.players[seat].spellbook = vec![card("Bosk Troll"); 10].into();
            state.players[seat].atlas = vec![card("Valley"); 10].into();
            state.gain_mana(player, 20);
        }
        let rotate = original.is_some();
        // The original anchor turns into the opposite corner. Cargo remains
        // on that same physical portion when the whole realm turns around.
        let attachment = |unit: Unit| {
            if rotate { far_corner(unit.card, unit.sq) } else { unit.sq }
        };
        let mut bearer = None;
        let mut dying = vec![];
        for (time, piece) in self.pieces.iter().enumerate() {
            let sq = if rotate { 19 - piece.sq } else { piece.sq };
            match piece.card.def().card_type {
                CardType::Site => {
                    let mut site = Site::played(piece.card, piece.owner, sq);
                    site.entered_at = time as u32 + 1;
                    state.sites[usize::from(sq)] = Some(site);
                }
                CardType::Minion => {
                    // Settling the board drops a minion that its bearer cannot carry.
                    let carrier = bearer.filter(|_| piece.carried).and_then(|id| state.unit_index(id)).map(|slot| state.units[slot]);
                    let sq = carrier.map_or(sq, attachment);
                    let sq = match Footprint::for_entry(piece.card) {
                        Some(Footprint::OuterRing | Footprint::EveryLocation) => 0,
                        _ if rotate => 19 - far_corner(piece.card, 19 - sq),
                        _ => sq,
                    };
                    let entered = summon_token(&mut state, piece.card, piece.owner, sq, Region::Surface);
                    let Some(slot) = entered.and_then(|id| state.unit_index(id)) else { continue };
                    state.units[slot].entered_turn = if piece.fresh { state.turn } else { 1 };
                    state.units[slot].tapped = piece.tapped;
                    // The outer ring has a fixed footprint. Moving its anchor
                    // cannot make it a passenger of an interior bearer.
                    state.units[slot].carried_by = carrier
                        .filter(|unit| locations(&state, &state.units[slot]).any(|at| occupies(&state, unit, at)))
                        .map(|unit| unit.id);
                    bearer = entered;
                    if piece.dying { dying.extend(entered); }
                }
                _ => {
                    // A carried Treasure is sacrificed on surfacing. Leave it
                    // loose here so pickup can trigger that event in play.
                    let bearer = bearer
                        .filter(|_| piece.carried && !piece.card.def().is_monument)
                        .filter(|_| !matches!(piece.card.def().name, "Buried Treasure" | "Sunken Treasure"))
                        .and_then(|id| state.unit_index(id))
                        .map(|slot| state.units[slot]);
                    // Minions can bring artifacts with them, and fill the realm.
                    if state.artifacts.is_full() { continue; }
                    let id = state.alloc_id();
                    state.artifacts.push(Artifact {
                        id,
                        card: piece.card,
                        owner: piece.owner,
                        controller: bearer.map_or(piece.owner, |unit| unit.controller),
                        sq: bearer.map_or(sq, attachment),
                        region: Region::Surface,
                        carried_by: bearer.map(|unit| unit.id),
                        tapped: false,
                        facing: 0,
                    });
                }
            }
        }
        for id in dying {
            if let Some(slot) = state.unit_index(id) {
                state.units[slot].damage = state.unit_defence(&state.units[slot]).max(1);
            }
        }
        validate_world(View::new(&state)).expect("well-formed generated board");
        state
    }
}

/// Find the opposite corner independently of the engine's placement code.
/// A rectangle can span the edge of the realm when the edges connect.
fn far_corner(card: CardId, sq: u8) -> u8 {
    let (x, y) = xy_of(sq);
    let (dx, dy) = match Footprint::for_entry(card) {
        Some(Footprint::TwoByTwo) => (1, 1),
        Some(Footprint::Horizontal) => (1, 0),
        Some(Footprint::Vertical) => (0, 1),
        Some(Footprint::OuterRing | Footprint::EveryLocation) => return 19,
        _ => return sq,
    };
    sq_of((x + dx) % GRID_W, (y + dy) % GRID_H)
}

/// Some actions name storage slots, which differ without the game differing.
pub fn names_a_slot(action: &Action) -> bool {
    let text = format!("{action:?}");
    ["units:", "artifacts:", "slots:", "hand_idx", "cemetery_idx", "index:", "Hand(", "Cemetery("].iter().any(|slot| text.contains(slot))
}

/// What the players could see change, whatever the storage order.
pub fn view(state: &GameState) -> Vec<String> {
    let mut out = vec![format!("phase {:?} pending {}", state.phase, state.has_pending_response())];
    for unit in &state.units {
        let (attack, defence) = (state.unit_attack(unit), state.unit_defence(unit));
        out.push(format!(
            "{} #{}: player {} sq {} {:?} power {attack}/{defence} damage {} life {} keywords {:x} disabled {} silenced {} stealth {} ward {} tapped {} carried {:?}",
            unit.card.def().name, unit.id, unit.controller, unit.sq, unit.region, unit.damage, unit.life,
            state.unit_keywords(unit).0, unit.is_disabled(), unit.silenced, unit.stealth, unit.ward, unit.tapped, unit.carried_by,
        ));
    }
    for artifact in &state.artifacts {
        out.push(format!("{} #{}: sq {} {:?} carried {:?}", artifact.card.def().name, artifact.id, artifact.sq, artifact.region, artifact.carried_by));
    }
    for aura in &state.auras {
        out.push(format!("{} #{}: player {} squares {:x}", aura.card.def().name, aura.id, aura.controller, aura.sq_mask));
    }
    for site in state.sites.iter().flatten() {
        out.push(format!("site {} {}: player {} ward {} rubble {}", site.sq, site.card.def().name, site.controller, site.ward, site.is_rubble));
    }
    for player in 0..2u8 {
        let seat = &state.players[usize::from(player)];
        for (zone, cards) in [("hand", seat.hand.to_vec()), ("cemetery", seat.cemetery.to_vec()), ("banished", seat.banished.to_vec())] {
            out.extend(cards.iter().map(|card| format!("player {player} {zone} {}", card.def().name)));
        }
        out.push(format!("player {player}: mana {} threshold {:?}", state.available_mana(player), state.thresholds_of(player)));
        let actions = offers(state, player);
        out.extend(actions.iter().filter(|action| !names_a_slot(action)).map(|action| format!("player {player} may {action:?}")));
    }
    out.sort();
    out
}

/// What is in the realm and each player's cards, seen by `player` as if they were player 0.
pub fn seen_by(state: &GameState, player: u8) -> Vec<String> {
    let side = |owner: u8| if owner == player { "mine" } else { "theirs" };
    let square = |sq: u8| if player == 0 { sq } else { 19 - sq };
    let mut out = vec![format!("phase {:?} pending {}", state.phase, state.has_pending_response())];
    // Avatars are created in seat order, so their IDs differ between the two views.
    let name = |id: u16| match state.unit_index(id).map(|slot| &state.units[slot]) {
        Some(unit) if unit.is_avatar => format!("{} Avatar", side(unit.owner)),
        Some(unit) => unit.card.def().name.to_owned(),
        None => "nobody".to_owned(),
    };
    for unit in &state.units {
        let mut occupied: Vec<_> = locations(state, unit).map(|at| (square(at.sq), at.region)).collect();
        occupied.sort_by_key(|&(sq, region)| (sq, region as u8));
        out.push(format!(
            "{}: {} {:?} power {}/{} damage {} life {} keywords {:x} disabled {} silenced {} stealth {} ward {} tapped {} carried {:?}",
            unit.card.def().name, side(unit.controller), occupied,
            state.unit_attack(unit), state.unit_defence(unit), unit.damage, unit.life, state.unit_keywords(unit).0,
            unit.is_disabled(), unit.silenced, unit.stealth, unit.ward, unit.tapped, unit.carried_by.map(name),
        ));
        for card in state.pith_imp_spells(unit.id, unit.controller) {
            out.push(format!("{} at {occupied:?} holds {}", side(unit.controller), card.def().name));
        }
    }
    for artifact in &state.artifacts {
        out.push(format!("{}: {} sq {} {:?} carried {:?}", artifact.card.def().name, side(artifact.owner), square(artifact.sq), artifact.region, artifact.carried_by.map(name)));
    }
    for site in state.sites.iter().flatten() {
        out.push(format!("site {} {}: {} ward {} rubble {}", square(site.sq), site.card.def().name, side(site.controller), site.ward, site.is_rubble));
    }
    for owner in 0..2u8 {
        let seat = &state.players[usize::from(owner)];
        for sq in 0..NUM_SQUARES as u8 {
            if state.harbinger_squares[usize::from(owner)] & (1 << sq) != 0 {
                out.push(format!("{} marked {}", side(owner), square(sq)));
            }
        }
        for (zone, cards) in [("hand", seat.hand.to_vec()), ("cemetery", seat.cemetery.to_vec()), ("banished", seat.banished.to_vec())] {
            out.extend(cards.iter().map(|card| format!("{} {zone} {}", side(owner), card.def().name)));
        }
        out.push(format!("{}: mana {} threshold {:?}", side(owner), state.available_mana(owner), state.thresholds_of(owner)));
        let mut kinds = BTreeMap::<String, usize>::new();
        for action in offers(state, owner) {
            let text = format!("{action:?}");
            *kinds.entry(text.split([' ', '(']).next().unwrap().to_owned()).or_default() += 1;
        }
        out.extend(kinds.into_iter().map(|(kind, count)| format!("{} {kind} offers: {count}", side(owner))));
    }
    out.sort();
    out
}

/// The same game with its units and artifacts stored in another order.
pub fn reordered(state: &GameState, mut order: u64) -> GameState {
    let mut other = state.clone();
    let mut below = |n: usize| {
        order = order.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
        ((order >> 33) % n as u64) as usize
    };
    for i in (1..other.units.len()).rev() { let j = below(i + 1); other.units.as_mut_slice().swap(i, j); }
    for i in (1..other.artifacts.len()).rev() { let j = below(i + 1); other.artifacts.as_mut_slice().swap(i, j); }
    other
}

pub fn offers(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &*CARDS)
}

pub fn settle(state: &mut GameState) {
    check_state_based_with::<false, _>(state, &*CARDS, &mut vec![]);
}

/// Play one action for the player who is due to act.
pub fn act(state: &mut GameState, action: Action) -> Verdict {
    let player = state.action_player();
    apply_action_with::<false, _>(state, player, action, &*CARDS, &mut vec![]).map_err(|error| format!("{action:?}: {error}"))
}

/// Two accounts of a game that should agree.
pub fn same(what: &str, first: &[String], then: &[String]) -> Verdict {
    if first == then { return Ok(()); }
    let only = |x: &[String], y: &[String]| {
        // Different multiplicities of the same action also matter.
        let mut remaining = y.to_vec();
        x.iter().filter(|line| {
            if let Some(index) = remaining.iter().position(|candidate| candidate == *line) {
                remaining.swap_remove(index);
                false
            } else {
                true
            }
        }).take(4).map(|line| format!("\n      {line}")).collect::<String>()
    };
    Err(format!("{what}\n    first:{}\n    then:{}", only(first, then), only(then, first)))
}

/// A named card, for boards that are written out.
pub fn piece(name: &str, owner: u8, sq: u8) -> Piece {
    let card = card_by_name(name).unwrap_or_else(|| panic!("no card named {name}"));
    Piece { card, owner, sq, dying: false, tapped: false, carried: false, fresh: false }
}

impl Scenario {
    /// Two Sorcerers with these pieces, and player 0 to act.
    pub fn plain(pieces: Vec<Piece>) -> Self {
        let avatars = [card_by_name("Sorcerer").unwrap(); 2];
        Self { avatars, active: 0, pieces, hands: [vec![], vec![]], choices: vec![], order: 0 }
    }

    /// The same game with these cards in play or in hand, where the first pieces were.
    fn with(mut self, cards: &[CardId]) -> Self {
        for (slot, &card) in cards.iter().enumerate() {
            match card.def().card_type {
                CardType::Magic | CardType::Aura => self.hands[usize::from(self.active)].insert(0, card),
                CardType::Avatar => self.avatars[usize::from(self.active)] = card,
                _ => match self.pieces.get_mut(slot) {
                    Some(piece) => piece.card = card,
                    None => self.pieces.push(Piece { card, owner: self.active, sq: SQUARES[slot % SQUARES.len()], dying: false, tapped: false, carried: false, fresh: false }),
                },
            }
        }
        self
    }

    /// Play the scenario's actions. `check` sees the state before each of them and
    /// after the last, until the game is over.
    pub fn play(&self, mut check: impl FnMut(&GameState) -> Verdict) -> Verdict {
        let mut state = self.build();
        settle(&mut state);
        let mut last = "settling".to_owned();
        for step in 0..=self.choices.len() {
            if state.phase == Phase::Over { break; }
            check(&state).map_err(|error| format!("{error}\n    after {last}"))?;
            let actions = offers(&state, state.action_player());
            let Some(&choice) = self.choices.get(step).filter(|_| !actions.is_empty()) else { break };
            let action = actions[usize::from(choice) % actions.len()];
            // An offer that is refused belongs to its own property.
            if act(&mut state, action).is_err() { break; }
            last = format!("{action:?}");
        }
        Ok(())
    }

    /// The offered actions, or a sample when there are thousands.
    pub fn sample(&self, actions: Vec<Action>) -> Vec<Action> {
        let stride = actions.len().div_ceil(60).max(1);
        actions.into_iter().skip(self.order as usize % stride).step_by(stride).collect()
    }
}

/// Whether every one of these cards is in the scenario.
fn contains(scenario: &[&str], cards: &[&str]) -> bool {
    let mut left = scenario.to_vec();
    cards.iter().all(|card| left.iter().position(|have| have == card).map(|i| left.swap_remove(i)).is_some())
}

/// A panic breaks a property like any other failure.
fn run(property: &dyn Fn(&Scenario) -> Verdict, scenario: &Scenario) -> Verdict {
    catch_unwind(AssertUnwindSafe(|| property(scenario))).unwrap_or_else(|panic| {
        let text = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).into()));
        Err(format!("panic: {}", text.unwrap_or_default()))
    })
}

/// Removing a card changes the list of legal actions, so the same choices play a
/// different game. Remove cards one at a time and look for new choices that
/// still break the property.
fn minimize(mut best: Scenario, property: &dyn Fn(&Scenario) -> Verdict) -> (Scenario, String) {
    let mut error = run(property, &best).unwrap_err();
    let mut random = best.order | 1;
    let mut attempt = |smaller: Scenario, tries: usize| {
        (0..tries).find_map(|i| {
            let mut trial = smaller.clone();
            if i > 0 {
                for value in trial.choices.iter_mut().map(Some).chain([None]) {
                    random = random.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
                    match value { Some(value) => *value = (random >> 40) as u16, None => trial.order = random }
                }
            }
            run(property, &trial).err().map(|error| (trial, error))
        })
    };
    loop {
        let mut smaller = vec![];
        let mut without = |change: &dyn Fn(&mut Scenario)| {
            let mut next = best.clone();
            change(&mut next);
            smaller.push(next);
        };
        for player in 0..2 {
            if best.avatars[player].def().name != "Sorcerer" {
                without(&|next| next.avatars[player] = card_by_name("Sorcerer").unwrap());
            }
            for i in 0..best.hands[player].len() { without(&|next| { next.hands[player].remove(i); }); }
        }
        for i in 0..best.pieces.len() { without(&|next| { next.pieces.remove(i); }); }
        if !best.choices.is_empty() { without(&|next| { next.choices.pop(); }); }
        let Some((next, reason)) = smaller.into_iter().find_map(|next| attempt(next, 60)) else { break };
        (best, error) = (next, reason);
    }
    for i in 0..best.pieces.len() {
        for change in [|p: &mut Piece| p.dying = false, |p: &mut Piece| p.tapped = false, |p: &mut Piece| p.carried = false, |p: &mut Piece| p.fresh = false] {
            let mut next = best.clone();
            change(&mut next.pieces[i]);
            if let Some((next, reason)) = attempt(next, 1) { (best, error) = (next, reason); }
        }
    }
    (best, error)
}

/// The rule under test, and how hard to look for a game that breaks it.
pub struct Property {
    pub games: u32,
}

impl Property {
    /// Deal games on every core and fail with the smallest one that breaks `rule`.
    ///
    /// With `SURVEY=60` it looks for a minute and lists every broken game instead.
    /// With `WITH="Holy Water + Pied Piper of Hameln"` those cards are in every game.
    #[track_caller]
    pub fn holds(self, rule: impl Fn(&Scenario) -> Verdict + Sync) {
        let survey = std::env::var("SURVEY").ok().map(|text| Duration::from_secs(text.parse().expect("SURVEY is a number of seconds")));
        // Only an explicit survey is time-limited. A slow machine still
        // runs the entire declared sample in a normal verification run.
        let end = survey.map(|duration| Instant::now() + duration);
        let found = Mutex::new(BTreeMap::<Vec<&str>, String>::new());
        let stop = AtomicBool::new(false);
        let workers = std::thread::available_parallelism().map_or(1, usize::from) as u32;
        // Fixed-size batches make a printed seed replayable on any core count.
        // A normal run still samples fresh games unless PROPTEST_RNG_SEED is set.
        let seed = match Config::default().rng_seed {
            RngSeed::Random => RandomState::new().hash_one("sorcery"),
            RngSeed::Fixed(seed) => seed,
        };
        let batch = if survey.is_some() { 400 } else { 250 };
        let with: Vec<CardId> = std::env::var("WITH").iter().flat_map(|names| names.split(" + "))
            .map(|name| card_by_name(name).unwrap_or_else(|| panic!("no card named {name}")))
            .collect();
        std::thread::scope(|scope| {
            for worker in 0..workers {
                let (rule, found, stop, with) = (&rule, &found, &stop, &with);
                scope.spawn(move || {
                    for round in (u64::from(worker)..).step_by(workers as usize) {
                        if stop.load(Relaxed) || end.is_some_and(|deadline| Instant::now() > deadline) { return; }
                        let cases = if survey.is_some() {
                            batch
                        } else {
                            let start = round * u64::from(batch);
                            if start >= u64::from(self.games) { return; }
                            batch.min(self.games - start as u32)
                        };
                        let config = Config {
                            cases, max_shrink_iters: 2000, failure_persistence: None,
                            rng_seed: RngSeed::Fixed(seed.wrapping_add(round.wrapping_mul(0x9e37_79b9_7f4a_7c15))),
                            ..Config::default()
                        };
                        let result = TestRunner::new(config).run(&deal().prop_map(|scenario| scenario.with(with)), |scenario| {
                            if stop.load(Relaxed) || end.is_some_and(|deadline| Instant::now() > deadline) {
                                return Ok(());
                            }
                            if survey.is_some() {
                                let cards = scenario.cards();
                                if found.lock().unwrap().keys().any(|known| contains(&cards, known)) {
                                    return Ok(());
                                }
                            }
                            run(rule, &scenario).map_err(TestCaseError::fail)
                        });
                        if let Err(TestError::Abort(reason)) = &result {
                            panic!("failed to generate games with PROPTEST_RNG_SEED={seed}: {reason}");
                        }
                        if let Err(TestError::Fail(_, scenario)) = result {
                            if survey.is_none() && stop.swap(true, Relaxed) { return; }
                            let (small, reason) = minimize(scenario, rule);
                            let account = format!("{}\n    {reason}", small.describe());
                            found.lock().unwrap().insert(small.cards(), account);
                        }

                    }
                });
            }
        });
        let found = found.into_inner().unwrap();
        for (cards, account) in &found { println!("\n## {}\n{account}", cards.join(" + ")); }
        assert!(found.is_empty(), "{} games break this property, replay with PROPTEST_RNG_SEED={seed}", found.len());
    }
}
