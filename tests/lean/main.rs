//! Compares the engine with the Lean models in `verification/`.
//!
//! Lean lists cases with the results the rules allow. Rust plays the same cases
//! through the engine. Run one comparison with `cargo test --test lean fight_boards`.
//! These tests need Lean, which `elan` installs from `verification/lean-toolchain`.
use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::LazyLock;

mod board;
mod carrying;
mod collection;
mod costs;
mod damage;
mod death_replacement;
#[cfg(feature = "ecs-replay")]
mod deaths;
mod dodge_roll;
mod entry_window;
mod fights;
mod movement;
mod mulligans;
mod projectiles;
mod reachability;
#[cfg(feature = "ecs-replay")]
mod shuffles;
mod summon_entries;
mod triggers;

fn models() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("verification")
}

fn finish(mut command: Command, input: &str) -> Output {
    let program = command.get_program().to_owned();
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("could not start {program:?}: {error}. These tests need Lean, see verification/README.md"));
    let mut stdin = child.stdin.take().unwrap();
    std::thread::scope(|scope| {
        scope.spawn(move || { let _ = stdin.write_all(input.as_bytes()); });
        child.wait_with_output().unwrap()
    })
}

fn succeed(command: Command, input: &str) -> String {
    let output = finish(command, input);
    let [out, err] = [output.stdout, output.stderr].map(|bytes| String::from_utf8(bytes).unwrap());
    assert!(output.status.success(), "{out}{err}");
    out
}

/// Every model is built once, however many comparisons run.
static BUILD: LazyLock<Result<(), String>> = LazyLock::new(|| {
    let mut lake = Command::new("lake");
    lake.arg("build").current_dir(models());
    let output = finish(lake, "");
    let text = [output.stdout, output.stderr].map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).concat();
    if output.status.success() { Ok(()) } else { Err(text) }
});

fn lean(arguments: &[&str], input: &str) -> String {
    if let Err(error) = &*BUILD { panic!("the Lean models do not build\n{error}") }
    let mut lake = Command::new("lake");
    lake.args(["env", "lean", "-DwarningAsError=true"]).args(arguments).current_dir(models());
    succeed(lake, input)
}

/// What a trace program in `verification/traces/` prints for this input.
fn trace(file: &str, input: &str) -> String {
    lean(&["--run", &format!("traces/{file}")], input)
}

/// What a trace program prints when `verification/lakefile.toml` compiles it.
fn compiled_trace(name: &str) -> String {
    if let Err(error) = &*BUILD { panic!("the Lean models do not build\n{error}") }
    succeed(Command::new(models().join(".lake/build/bin").join(name)), "")
}

/// What the card compiler reports.
fn codegen(query: &str) -> String {
    let mut codegen = Command::new(env!("CARGO"));
    codegen.args(["run", "--locked", "--quiet", "--example", "codegen", "--", query]).current_dir(env!("CARGO_MANIFEST_DIR"));
    succeed(codegen, "")
}

#[track_caller]
fn same(lean: &str, engine: &str) {
    for (number, (lean, engine)) in lean.lines().zip(engine.lines()).enumerate() {
        assert_eq!(lean, engine, "line {}: Lean on the left, the engine on the right", number + 1);
    }
    assert_eq!(lean.lines().count(), engine.lines().count(), "a different number of cases");
    assert!(!lean.is_empty(), "no cases");
}

fn fixture_text(name: &str) -> String {
    std::fs::read_to_string(models().join("fixtures").join(name)).unwrap()
}

/// Lean still prints the rows that a Rust gameplay test reads.
#[track_caller]
fn fixture(file: &str, rows: &str) {
    let saved = fixture_text(rows);
    same(&trace(file, ""), &saved);
}

/// Every sequence of up to `longest` items.
fn sequences<T: Copy>(items: &[T], longest: usize) -> Vec<Vec<T>> {
    let mut all = vec![vec![]];
    let mut start = 0;
    for _ in 0..longest {
        let end = all.len();
        for i in start..end {
            for &item in items {
                let mut next = all[i].clone();
                next.push(item);
                all.push(next);
            }
        }
        start = end;
    }
    all
}

#[test]
fn proofs_rely_only_on_the_standard_axioms() {
    let report = lean(&["Audit.lean"], "");
    assert!(report.contains("theorem declarations across"), "{report}");
}

#[test]
fn trigger_order() {
    let mut cases = String::new();
    for ids in ["", "0", "01", "012", "010"] {
        for operations in sequences(&['0', '1', '2', 'f', 'n'], 4) {
            cases += &format!("{ids}/{}\n", operations.iter().collect::<String>());
        }
    }
    cases += "012/21fnnnn\n";
    cases += &format!("{}/{}f{}\n", "0123456789".repeat(4), "9876543210".repeat(4), "n".repeat(41));
    same(&trace("Trace.lean", &cases), &triggers::run(&cases));
}

#[cfg(feature = "ecs-replay")]
#[test]
fn death_waves() {
    let choices: Vec<String> = ["0", "1"].iter().flat_map(|player| ["0", "1", "2", "3", "9"].map(|id| format!("{player}{id}"))).collect();
    let choices: Vec<&str> = choices.iter().map(String::as_str).collect();
    let mut cases = String::new();
    for active in 0..2 {
        for (zero, one) in (0..3).flat_map(|zero| (0..3).map(move |one| (zero, one))) {
            for operations in sequences(&choices, 2) {
                cases += &format!("{active}{zero}{one}/{}\n", operations.concat());
            }
        }
        for child in [2, 3] {
            let other = 1 - active;
            cases += &format!("n{active}/{other}{child}{active}9{active}{child}{active}{child}\n");
        }
    }
    for order in 0..8 {
        let [a, b, c] = [order >> 2 & 1, 2 + (order >> 1 & 1), 4 + (order & 1)];
        cases += &format!("w/190{a}190{b}190{c}05\n");
    }
    same(&trace("DeathTrace.lean", &cases), &deaths::run(&cases));
}

#[test]
fn collection_observation() {
    let mut cases = String::new();
    for cards in sequences(&['a', 'v', 't', 'w', 'x'], 3) {
        let draws: String = cards.iter().collect();
        cases += &format!("{draws}/\n");
        for play in ['v', 't'].iter().filter(|play| cards.contains(play)) {
            cases += &format!("{draws}/{play}\n");
        }
    }
    cases += "vwwatxxvta/t\n";
    same(&trace("CollectionTrace.lean", &cases), &collection::run(&cases));
}

#[test]
fn opening_hands() {
    let mut cases = String::new();
    for n in [6, 7] {
        for a in 0..if n == 6 { 4 } else { 1 } {
            for b in 0..4 {
                for picks in sequences(&(0..n).collect::<Vec<_>>(), 3) {
                    if picks.iter().collect::<BTreeSet<_>>().len() == picks.len() {
                        let picks: String = picks.iter().map(|pick| format!(" {pick}")).collect();
                        cases += &format!("{n} {a} {b}{picks}\n");
                    }
                }
            }
        }
    }
    same(&trace("MulliganTrace.lean", &cases), &mulligans::run(&cases));
}

#[cfg(feature = "ecs-replay")]
#[test]
fn shuffled_piles() {
    same(&trace("ShuffleTrace.lean", ""), &shuffles::run(""));
}

/// Random boards of almost every minion. Lean works out who controls each unit,
/// whether it is silenced and its power, from the rules the compiler exports.
#[test]
fn ongoing_effects_on_whole_boards() {
    let rules = codegen("--board-rules");
    let boards = board::deal(&rules, 4_000);
    let cases: String = boards.iter().map(|board| format!("{}\n", board.case)).collect();
    board::compare(&boards, &trace("BoardTrace.lean", &format!("{rules}\n{cases}")));
}

/// The compiler exports every layered write in the catalogue. Lean finds the
/// pairs whose order matters, and each one needs a reviewed verdict.
#[test]
fn order_of_ongoing_effects() {
    let found = trace("LayerOrderTrace.lean", &codegen("--layer-rules"));
    same(&found, &fixture_text("layer-order.txt"));
    let pair = |line: &str, columns: [usize; 4]| {
        let fields: Vec<_> = line.split('\t').collect();
        columns.map(|column| fields[column].to_owned())
    };
    let candidates: Vec<_> = found.lines().filter(|line| line.starts_with("review\t")).map(|line| pair(line, [1, 2, 4, 5])).collect();
    let reviewed = fixture_text("layer-review.txt");
    let reviewed: Vec<_> = reviewed.lines().map(|line| pair(line, [0, 1, 2, 3])).collect();
    assert_eq!(candidates, reviewed, "layer-review.txt needs a verdict for each pair");
}

macro_rules! fixtures {
    ($($name:ident: $file:literal, $rows:literal;)*) => {
        $(#[test] fn $name() { fixture($file, $rows); })*
    };
}

fixtures! {
    frozen_selection_rows: "FrozenSelectionTrace.lean", "frozen-selection.txt";
    power_control_rows: "PowerControlTrace.lean", "power-control.txt";
    power_removal_rows: "PowerRemovalTrace.lean", "power-removal.txt";
    declared_draw_rows: "DeclaredDrawTrace.lean", "declared-draw.txt";
    first_turn_rows: "StartTrace.lean", "start.txt";
    reveal_rows: "RevealTrace.lean", "reveal.txt";
    arrival_rows: "ArrivalTrace.lean", "arrivals.txt";
    priority_rows: "PriorityTrace.lean", "priority.txt";
}

#[test]
fn fight_boards() {
    fights::run(&compiled_trace("fight_trace"));
}

/// Lean lists boards with every legal result, and the engine plays them.
macro_rules! boards {
    ($($name:ident: $file:literal, $module:ident;)*) => {
        $(#[test] fn $name() { $module::run(&trace($file, "")); })*
    };
}

boards! {
    carried_cargo: "CarryTrace.lean", carrying;
    damage_boards: "DamageTrace.lean", damage;
    dodge_roll_replies: "DodgeRollTrace.lean", dodge_roll;
    dying_minions: "DeathReplacementTrace.lean", death_replacement;
    movement_destinations: "MovementTrace.lean", movement;
    prices: "CostTrace.lean", costs;
    projectile_shots: "ProjectileTrace.lean", projectiles;
    simultaneous_entries: "EntryWindowTrace.lean", entry_window;
    successive_entries: "SummonEntriesTrace.lean", summon_entries;
    two_step_targeting: "ReachabilityTrace.lean", reachability;
}
