//! Deals random boards of units, Auras and artifacts, and plays Mesmerism on
//! some of the minions.
use sorcery_engine::StaticScriptRegistry;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, CardType, card_by_name};
use sorcery_engine::ecs::geometry::occupied_squares;
use sorcery_engine::effects::summon_token;
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, check_state_based, create_game};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{Artifact, Aura, GameState, Phase, Site};
use std::collections::BTreeMap;

pub struct Board {
    pub case: String,
    describe: Vec<String>,
    units: Vec<String>,
    engine: Vec<String>,
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
        (self.0 >> 33) as usize % sides
    }
}

/// `rules` has a row for each card that Lean knows. Boards name cards by row.
pub fn deal(rules: &str, count: usize) -> Vec<Board> {
    let rows: Vec<(CardId, bool)> = rules.lines()
        .map(|row| (card_by_name(row.split('\t').next().unwrap()).unwrap(), !row.ends_with('\t')))
        .collect();
    let pick = |keep: &dyn Fn(CardId, bool) -> bool| -> Vec<usize> {
        (0..rows.len()).filter(|&row| keep(rows[row].0, rows[row].1)).collect()
    };
    let minion = |card: CardId| card.def().card_type == CardType::Minion;
    let sorcerer = pick(&|card, _| card.def().name == "Sorcerer")[0];
    let active = pick(&|card, rules| minion(card) && rules);
    let plain = pick(&|card, rules| minion(card) && !rules);
    let giant = pick(&|card, _| card.def().name == "Mountain Giant")[0];
    let auras = pick(&|card, _| card.def().card_type == CardType::Aura);
    let faeries: Vec<usize> = rules.lines().enumerate()
        .filter(|(row, line)| minion(rows[*row].0) && line.split('\t').nth(5).unwrap().split('+').any(|t| t == "Faerie"))
        .map(|(row, _)| row).collect();
    let artifacts = pick(&|card, _| card.def().card_type == CardType::Artifact);
    assert!(plain.len() > 400, "only {} minions have no ongoing effect", plain.len());
    let registry = StaticScriptRegistry::build();
    let mut dice = Dice(1);
    let mut boards = vec![];
    while boards.len() < count {
        let mut table = Table { state: realm(), rows: &rows, events: vec![], describe: vec![], ids: vec![], placed: vec![] };
        for player in 0..2u8 { table.note(table.state.players[usize::from(player)].avatar_unit_id, player, [7, 12][usize::from(player)], sorcerer); }
        // Without gifts the board never settles, so it also shows units with no power.
        let gifts = dice.roll(2) == 0;
        for _ in 0..3 + dice.roll(8) {
            if gifts && dice.roll(3) == 0 && table.ids.len() > 2 {
                let target = 2 + dice.roll(table.ids.len() - 2);
                if table.give(target, dice.roll(2) as u8, &registry).is_none() { break; }
                continue;
            }
            let (player, corner) = (dice.roll(2) as u8, (dice.roll(3) * 5 + dice.roll(4)) as u8);
            match dice.roll(8) {
                0 => {
                    let row = auras[dice.roll(auras.len())];
                    // The Dream is dispelled when it covers no Faerie.
                    if rows[row].0.def().name == "A Midsummer Night's Dream" {
                        table.summon(faeries[dice.roll(faeries.len())], player, corner);
                    }
                    table.enchant(row, player, corner);
                    continue;
                }
                1 | 2 => {
                    let row = artifacts[dice.roll(artifacts.len())];
                    let bearer = (dice.roll(5) != 0).then(|| dice.roll(table.ids.len()));
                    table.equip(row, bearer, dice.roll(4), dice.roll(20) as u8);
                    continue;
                }
                _ => {}
            }
            let (row, sq) = match dice.roll(12) {
                0 => (giant, corner),
                n => {
                    let cards = if n % 2 == 0 { &active } else { &plain };
                    (cards[dice.roll(cards.len())], dice.roll(20) as u8)
                }
            };
            table.summon(row, player, sq);
        }
        // A departure can do anything, so a board is compared only if nothing has left or moved.
        if let Some(engine) = table.view() {
            let units = table.ids.iter().map(|&(_, event)| table.describe[event].clone()).collect();
            boards.push(Board { case: table.events.join(" "), describe: table.describe, units, engine });
        }
    }
    boards
}

fn realm() -> GameState {
    let card = |name| card_by_name(name).unwrap();
    let deck = || DeckSpec { avatar: card("Sorcerer"), atlas: vec![], spellbook: vec![], collection: vec![] };
    let mut state = create_game([deck(), deck()], 1);
    state.phase = Phase::Main;
    state.turn = 5;
    for sq in 0..20u8 {
        let name = ["Spire", "Valley", "Stream", "Wasteland"][usize::from(sq % 4)];
        state.sites[usize::from(sq)] = Some(Site::played(card(name), u8::from(sq >= 10), sq));
    }
    for (player, sq) in [(0u8, 7), (1, 12)] {
        let slot = state.unit_index(state.players[usize::from(player)].avatar_unit_id).unwrap();
        state.units[slot].sq = sq;
        state.gain_mana(player, 60);
    }
    state
}

struct Table<'a> {
    state: GameState,
    rows: &'a [(CardId, bool)],
    events: Vec<String>,
    describe: Vec<String>,
    /// The ID and event of each unit.
    ids: Vec<(u16, usize)>,
    /// The ID and squares of each permanent when it entered.
    placed: Vec<(u16, u32)>,
}

impl Table<'_> {
    fn note(&mut self, id: u16, player: u8, sq: u8, row: usize) {
        self.ids.push((id, self.events.len()));
        self.placed.push((id, occupied_squares(&self.state.units[self.state.unit_index(id).unwrap()])));
        self.events.push(format!("u/{player}/{sq}/{row}"));
        self.describe.push(format!("{} of player {player} at {sq}", self.rows[row].0.def().name));
    }

    fn summon(&mut self, row: usize, player: u8, sq: u8) {
        if let Some(id) = summon_token(&mut self.state, self.rows[row].0, player, sq, Region::Surface) {
            self.note(id, player, sq, row);
        }
    }

    fn enchant(&mut self, row: usize, player: u8, sq: u8) {
        let id = self.state.alloc_id();
        self.state.auras.push(Aura {
            animation: None, copied_from: None, mesmerism: None, owner: player, id, card: self.rows[row].0,
            controller: player, sq_mask: 0b110_0011 << sq, entered_turn: 1, entered_at: 0, border: None,
        });
        self.placed.push((id, 0b110_0011 << sq));
        check_state_based(&mut self.state);
        self.events.push(format!("u/{player}/{sq}/{row}"));
        self.describe.push(format!("{} of player {player} over {sq}", self.rows[row].0.def().name));
    }

    /// Conjure an artifact at `sq`, or in one of the squares its bearer occupies.
    fn equip(&mut self, row: usize, bearer: Option<usize>, part: usize, sq: u8) {
        let card = self.rows[row].0;
        let bearer = bearer.map(|unit| self.ids[unit]).and_then(|(id, event)| {
            let unit = self.state.units[self.state.unit_index(id)?];
            let squares: Vec<u8> = (0..20).filter(|sq| occupied_squares(&unit) & 1 << sq != 0).collect();
            Some((id, event, squares[part % squares.len()]))
        });
        let sq = bearer.map_or(sq, |(.., sq)| sq);
        let id = self.state.alloc_id();
        self.state.artifacts.push(Artifact {
            id, card, owner: 0, controller: 0, sq, region: Region::Surface, carried_by: bearer.map(|(id, ..)| id),
            tapped: false, facing: 0,
        });
        self.placed.push((id, 1 << sq));
        check_state_based(&mut self.state);
        let (event, holder) = bearer.map_or(("-".into(), "nobody".into()),
            |(_, event, _)| (event.to_string(), self.describe[event].clone()));
        self.events.push(format!("a/{event}/{sq}/{row}"));
        self.describe.push(format!("{} at {sq} carried by {holder}", card.def().name));
    }

    /// `None` when casting left a choice open.
    fn give(&mut self, target: usize, player: u8, registry: &StaticScriptRegistry) -> Option<()> {
        let (id, event) = self.ids[target];
        self.state.active_player = player;
        self.state.players[usize::from(player)].hand = vec![card_by_name("Mesmerism").unwrap()];
        let cast = expand_actions_with(&self.state, player, registry).into_iter()
            .find(|action| matches!(action, Action::CastMagic { target_unit, .. } if *target_unit == Some(id)));
        let Some(cast) = cast else { return Some(()) };
        let warded = self.state.units[self.state.unit_index(id).unwrap()].ward;
        apply_action_with::<false, _>(&mut self.state, player, cast, registry, &mut vec![]).unwrap();
        if self.state.has_pending_response() { return None; }
        // A Ward stops the spell.
        if warded { return Some(()); }
        self.describe.push(format!("Mesmerism by player {player} on {}", self.describe[event]));
        self.events.push(format!("g/{event}/{player}"));
        Some(())
    }

    fn view(&self) -> Option<Vec<String>> {
        let state = &self.state;
        let there = |id, at| state.auras.iter().any(|aura| aura.id == id && aura.sq_mask == at)
            || state.artifacts.iter().any(|item| item.id == id && 1 << item.sq == at)
            || state.unit_index(id).is_some_and(|slot| occupied_squares(&state.units[slot]) == at);
        let moved = !self.placed.iter().all(|&(id, at)| there(id, at));
        let added = state.auras.len() + state.artifacts.len() + state.units.len() != self.placed.len();
        if moved || added || state.has_pending_response() { return None; }
        self.ids.iter().map(|&(id, _)| {
            let unit = &self.state.units[self.state.unit_index(id)?];
            let (attack, defence) = self.state.effective_stats(unit);
            Some(format!("{}/{}/{}/{attack}/{defence}", unit.controller, u8::from(unit.silenced), u8::from(unit.is_disabled())))
        }).collect()
    }
}

/// Reports the smallest boards on which Lean and the engine differ, and how
/// often each card does.
pub fn compare(boards: &[Board], lean: &str) {
    assert_eq!(lean.lines().count(), boards.len(), "a different number of boards");
    let mut cards = BTreeMap::<&str, usize>::new();
    let mut found = vec![];
    for (board, lean) in boards.iter().zip(lean.lines()) {
        if board.engine.join(" ") == lean { continue; }
        let mut report = board.describe.join("\n");
        for ((unit, lean), engine) in board.units.iter().zip(lean.split(' ')).zip(&board.engine) {
            if lean == engine { continue; }
            report += &format!("\n  {unit}: {lean} in Lean, {engine} in the engine");
            *cards.entry(unit.split(" of player").next().unwrap()).or_default() += 1;
        }
        found.push((board.describe.len(), report));
    }
    if found.is_empty() { return; }
    found.sort();
    let smallest: Vec<_> = found.iter().take(5).map(|(_, report)| report.as_str()).collect();
    panic!("{} boards differ, on cards {cards:?}\ncontroller/silenced/disabled/attack/defence\n\n{}",
        found.len(), smallest.join("\n\n"));
}
