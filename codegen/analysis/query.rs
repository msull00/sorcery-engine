use super::{Occurrence, Report};
use crate::{Card, catalog, dsl::{book, cards::ALL, traits::Row}};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

pub(crate) enum Query {
    All,
    LayerCycles,
    LayerRules,
    BoardRules,
    Explain(String),
    Bindings,
    Inventory,
    AuditCustom,
    Impact(String),
    Diff(std::path::PathBuf),
}

impl Query {
    pub fn run(self, report: &Report, cards: &[Card], slots: &[catalog::Slots]) -> Result<(), String> {
        let out = std::io::stdout().lock();
        match self {
            Self::AuditCustom => serde_json::to_writer_pretty(out, &report.audit_custom()),
            Self::Inventory => serde_json::to_writer(out, &report.inventory()),
            Self::Bindings => {
                print!("{}", report.binding_audit);
                return Ok(());
            }
            Self::Explain(name) => {
                let (i, key) = report.select(cards, &name)?;
                serde_json::to_writer_pretty(out, &report.explain_bound(&cards[i], &slots[i], key))
            }
            Self::All => serde_json::to_writer(out, report),
            Self::LayerCycles => serde_json::to_writer_pretty(out, &report.layer_cycles()),
            Self::LayerRules => {
                print!("{}", report.layer_rules());
                return Ok(());
            }
            Self::BoardRules => {
                print!("{}", report.board_rules(cards, slots));
                return Ok(());
            }
            Self::Impact(name) => {
                let (i, key) = report.select(cards, &name)?;
                serde_json::to_writer_pretty(out, &report.impact(&cards[i], key))
            }
            Self::Diff(path) => serde_json::to_writer_pretty(out, &report.diff(&path)),
        }
        .map_err(|error| format!("cannot write report: {error}"))
    }
}

fn join<'a, T: Ord + Copy>(
    keys: &std::collections::BTreeSet<T>,
    index: &'a BTreeMap<T, Vec<String>>,
) -> BTreeMap<T, &'a Vec<String>> {
    keys.iter()
        .filter_map(|k| index.get(k).map(|v| (*k, v)))
        .collect()
}

impl Report {
    pub(super) fn layer_cycles(&self) -> Vec<super::cycles::LayerCycle<&str>> {
        super::cycles::layer_cycles(self.occurrences.iter().map(|(id, row)| (id.as_str(), &row.ability)))
    }

    /// One tab-separated row per layered write, for the Lean ordering check.
    /// The row copies the typed terms and draws no conclusion about order.
    pub(super) fn layer_rules(&self) -> String {
        use crate::domain::{Need, Op};
        use std::fmt::Write;
        let mut out = String::new();
        for (id, row) in &self.occurrences {
            let a = &row.ability;
            for (output, term) in a.terms.iter().enumerate() {
                let Some(layer) = term.layer else { continue };
                let (change, resource) = match term.op {
                    Op::Write(r, change) => (format!("{change:?}"), format!("{r:?}")),
                    Op::Transfer(from, to) => ("Transfer".into(), format!("{from:?}>{to:?}")),
                    _ => continue,
                };
                let inputs: Vec<_> = a.inputs_for(output)
                    .filter(|&(i, _)| i != output)
                    .map(|(i, r)| {
                        let t = &a.terms[i];
                        let need = if let Op::Read(_, need) = t.op { need } else { Need::Absent };
                        let at = t.read_at.map_or("-".into(), |at| format!("{at:?}"));
                        format!("{:?}:{r:?}:{need:?}:{at}", t.role)
                    })
                    .collect();
                writeln!(out, "{id}\t{}\t{layer:?}\t{:?}\t{:?}\t{change}\t{resource}\t{}",
                    a.kind, term.duration, term.role, inputs.join(",")).unwrap();
            }
        }
        out
    }

    /// One tab-separated row per permanent whose ongoing effects on types,
    /// abilities, control and power are all typed rules, for the Lean board
    /// model. A permanent with any other effect on those is left out, and so
    /// is an artifact or Aura without one.
    pub(super) fn board_rules(&self, cards: &[Card], slots: &[catalog::Slots]) -> String {
        use crate::domain::{Layer, Lifetime, Op, Resource, Role};
        use std::fmt::Write;
        let shapes_a_board = |term: &crate::domain::Term| {
            matches!(term.duration, Lifetime::Continuous | Lifetime::SourcePresent)
                && term.layer.is_some_and(|layer| layer != Layer::Replacement)
                && matches!(term.op, Op::Write(Resource::Type | Resource::Form | Resource::Location | Resource::Abilities
                    | Resource::Disabled | Resource::Control | Resource::Power, _))
        };
        let mut out = String::new();
        for (card, slot) in cards.iter().zip(slots).filter(|(card, _)| matches!(card.kind.as_str(), "Minion" | "Avatar" | "Artifact" | "Aura")) {
            let prefix = format!("{}#", card.name);
            let terms: Vec<_> = self.occurrences.range(prefix.clone()..)
                .take_while(|(id, _)| id.starts_with(&prefix))
                .flat_map(|(_, row)| &row.ability.terms)
                .collect();
            // A minion that enters disabled depends on what happened since.
            if terms.iter().any(|term| term.role == Role::Source && term.layer.is_none()
                && matches!(term.op, Op::Write(Resource::Disabled, _))) { continue; }
            let effects = terms.iter().filter(|term| shapes_a_board(term)).count();
            let mut rules = catalog::board_rules(card, slot);
            let square = catalog::occupies_square(card);
            let unit = matches!(card.kind.as_str(), "Minion" | "Avatar");
            // A larger body is a layered write to where the unit is.
            if effects != rules.len() + usize::from(square) || !unit && rules.is_empty() { continue; }
            for (keyword, flag) in [("waterbound", "off-water"), ("landbound", "off-land")] {
                if card.keywords[keyword] == true { rules.push(format!("disable:-:Self:{flag}::")); }
            }
            let own_types = if crate::declarations::no_printed_tribes(card) { "ability" } else { "printed" };
            let mask = crate::declarations::element_mask(card);
            let elements: Vec<_> = ["Air", "Earth", "Fire", "Water"].into_iter().enumerate()
                .filter(|(bit, _)| mask & 1 << bit != 0).map(|(_, name)| name).collect();
            writeln!(out, "{}\t{}\t{}\t{}\t{own_types}\t{}\t{}\t{}\t{}\t{}", card.name, card.kind,
                card.attack.unwrap_or(0), card.defence.unwrap_or(1), card.subtypes.join("+"), elements.join("+"),
                card.rarity.as_deref().unwrap_or("-"), if square || card.kind == "Aura" { 2 } else { 1 }, rules.join(" ")).unwrap();
        }
        out
    }

    // Audit the typed exceptions independently of the ordinary analysis
    // summary. They must retain a real consumer and evidence for each key.
    pub(super) fn audit_custom(&self) -> Value {
        use crate::catalog::rule::{self, Handler, Rule};
        let mut exceptions = BTreeMap::new();
        let mut mapped = 0;
        for (name, handler, keys) in rule::exceptions() {
            let mut evidence = BTreeMap::new();
            let prefix = format!("{name}#");
            for (id, occurrence) in self.occurrences.range(prefix.clone()..)
                .take_while(|(id, _)| id.starts_with(&prefix))
            {
                let Some(Rule::Custom { handler: owner, .. }) = self.plans.get(id).map(|p| p.rule)
                    else { continue };
                assert_eq!(owner, handler, "wrong custom handler on {id}");
                let a = &occurrence.ability;
                assert!(keys.is_empty() || keys.contains(&a.key.as_str()), "unexpected custom key {id}");
                assert_eq!(a.binding, handler.binding(), "wrong owner on {id}");
                assert!(!matches!(a.consumer.as_str(), "" | "-" | "missing"), "missing consumer for {id}");
                assert!(matches!(a.coverage, crate::domain::Coverage::Exact | crate::domain::Coverage::Conservative)
                    && !a.terms.is_empty(), "unresolved custom effect on {id}");
                assert!(!matches!(a.tests.as_str(), "" | "-"), "missing regression for {id}");
                mapped += 1;
                evidence.insert(id, json!({
                    "binding": a.binding,
                    "coverage": a.coverage,
                    "consumer": a.consumer,
                    "tests": a.tests,
                    "operand": self.plans[id].operand,
                    "projector": self.plans[id].projector,
                }));
            }
            assert_eq!(evidence.len(), keys.len().max(1), "missing custom evidence for {name}");
            let mut entry = json!({
                "handler": handler,
                "reason": handler.reason(),
                "occurrences": evidence,
            });
            if let Handler::Permission(p) = handler {
                entry["permission"] = json!(p.to_string());
            }
            assert!(exceptions.insert(name, entry).is_none(), "duplicate custom owner {name}");
        }
        assert_eq!(mapped, self.plans.values().filter(|p| matches!(p.rule, Rule::Custom { .. })).count(),
            "unregistered custom rule");
        json!(exceptions)
    }

    /// Resolve printed names first. The snapshot rejects duplicate Rust symbols.
    pub(super) fn select<'a>(&self, cards: &[Card], input: &'a str) -> Result<(usize, Option<&'a str>), String> {
        let (name, key) = input.split_once('#').map_or((input, None), |(name, key)| (name, Some(key)));
        let i = cards.iter().position(|card| card.name == name)
            .or_else(|| cards.iter().position(|card| book::symbol(&card.name) == name))
            .ok_or_else(|| format!("unknown card {name:?}. Use an exact printed name or Rust symbol from --inventory"))?;
        if let Some(key) = key {
            let name = &cards[i].name;
            if !self.occurrences.contains_key(&format!("{name}#{key}")) {
                let keys: Vec<_> = self.instructions.iter()
                    .map(|(id, _)| &self.occurrences[id].ability)
                    .filter(|a| a.card == *name)
                    .map(|a| a.key.as_str())
                    .collect();
                return Err(if keys.is_empty() {
                    format!("{name} has no instructions. Omit the #key")
                } else {
                    format!("unknown instruction {key:?} for {name}. Use one of {}", keys.join(", "))
                });
            }
        }
        Ok((i, key))
    }

    fn declaration(row: &Row) -> Value {
        use crate::dsl::cards::Mode;
        let (mode, source) = match row.mode {
            Mode::Vanilla => ("vanilla", None),
            Mode::FromText => ("from_text", None),
            Mode::Keywords => ("keywords", None),
            Mode::Intrinsic => ("intrinsic", None),
            Mode::Shared(name) => ("shared", Some(name)),
            Mode::Body => ("body", None),
        };
        let declarations: Vec<_> = row.registrations.iter().map(|tag| json!({
            "tag": tag.name,
            "selector": tag.selector,
            "explicit_keys": tag.keys,
            "owner": tag.owner,
            "table": tag.table,
            "rust_type": (tag.rust_type)(),
        })).collect();
        json!({
            "kind": row.kind,
            "mode": mode,
            "shared_from": source,
            "keywords": row.keywords.iter().map(|k| format!("{k:?}")).collect::<Vec<_>>(),
            "properties": row.properties.iter().map(|p| format!("{p:?}")).collect::<Vec<_>>(),
            "declarations": declarations,
            "file": format!("codegen/dsl/cards/{}.rs", row.kind.to_ascii_lowercase()),
            "symbol": book::symbol(row.name),
        })
    }

    /// Tags describe the whole printing. The ledger can assign several
    /// occurrences to one execution, or several contributors to one clause.
    pub(super) fn inventory(&self) -> BTreeMap<&'static str, Value> {
        let mut inventory = BTreeMap::new();
        for row in ALL.iter().flat_map(|group| group.iter()) {
            let mut entry = Self::declaration(row);
            entry["instructions"] = json!([]);
            assert!(inventory.insert(row.name, entry).is_none(), "duplicate printing {}", row.name);
        }
        for (id, text) in &self.instructions {
            let card = &self.occurrences[id].ability.card;
            let entry = inventory.get_mut(card.as_str()).expect("missing printing declaration");
            entry["instructions"].as_array_mut().unwrap().push(self.instruction(id, text));
        }
        inventory
    }

    fn instruction(&self, id: &str, text: &str) -> Value {
        let occurrence = &self.occurrences[id];
        let a = &occurrence.ability;
        let plan = self.plans[id].review(a, &occurrence.effects);
        json!({
            "key": a.key,
            "instruction": text,
            "program": a.program,
            "plan": plan,
            "tests": a.tests,
            "checkpoint": a.checkpoint,
            "binding": plan.binding,
            "route": occurrence.route,
            "consumer": plan.consumer,
            "coverage": a.coverage,
            "effects": occurrence.effects,
            "terms": a.terms,
        })
    }

    fn executions(&self, card: &Card, key: Option<&str>) -> Value {
        #[derive(serde::Serialize)]
        struct Operation<'a> {
            index: usize,
            operand: &'a str,
            keys: Vec<&'a str>,
        }
        #[derive(serde::Serialize)]
        struct Invocation<'a> {
            binding: &'a str,
            hook: &'static str,
            keys: Vec<&'a str>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            operations: Vec<Operation<'a>>,
        }

        let mut groups = Vec::<Invocation>::new();
        let mut indices = BTreeMap::new();
        for (id, _) in &self.instructions {
            let a = &self.occurrences[id].ability;
            if a.card != card.name { continue; }
            let Some(exec) = &self.plans[id].execution else { continue };
            for &hook in &exec.hooks {
                let index = indices.entry((&a.binding, hook, exec.slot)).or_insert_with(|| {
                    groups.push(Invocation { binding: &a.binding, hook, keys: vec![], operations: vec![] });
                    groups.len() - 1
                });
                let group = &mut groups[*index];
                group.keys.push(&a.key);
                for &(index, ref operand) in &exec.operations {
                    let ops = &mut group.operations;
                    let position = ops.binary_search_by_key(&index, |op| op.index).unwrap_or_else(|at| {
                        ops.insert(at, Operation { index, operand, keys: vec![] });
                        at
                    });
                    assert_eq!(ops[position].operand, operand, "conflicting operation at {id} index {index}");
                    ops[position].keys.push(&a.key);
                }
            }
        }
        if let Some(key) = key {
            groups.retain(|group| group.keys.contains(&key));
        }
        json!(groups)
    }

    #[cfg(test)]
    pub(super) fn explain(&self, card: &Card) -> Value {
        self.explain_bound(card, &catalog::instructions(card), None)
    }

    pub(super) fn explain_bound(&self, card: &Card, slots: &catalog::Slots, key: Option<&str>) -> Value {
        let row = ALL.iter().flat_map(|group| group.iter()).find(|row| row.name == card.name)
            .expect("missing printing declaration");
        let mut declaration = Self::declaration(row);
        let mut derived = Vec::new();
        let mut instructions = Vec::new();
        for (id, text) in &self.instructions {
            let a = &self.occurrences[id].ability;
            if a.card != card.name { continue; }
            // Printed keywords can share generated_cards with a carry rule.
            if !a.key.starts_with("Keyword/") && catalog::text_rule(card, slots, &a.binding, &a.key, text) {
                derived.push(&a.key);
            }
            if key.is_none_or(|key| a.key == key) {
                instructions.push(self.instruction(id, text));
            }
        }
        declaration["text_derived_keys"] = json!(derived);
        json!({
            "card": card.name, "kind": card.kind, "text": card.text,
            "declaration": declaration,
            "selected_key": key,
            "analysis": "Instructions preserve ledger evidence. Executions group known dispatch slots and omit ungrouped rules. Actual plays depend on choices and game state.",
            "executions": self.executions(card, key),
            "instructions": instructions,
        })
    }

    pub(super) fn impact(&self, card: &Card, key: Option<&str>) -> Value {
        let mut out = BTreeMap::new();
        for (id, occ) in &self.occurrences {
            if occ.ability.card != card.name || key.is_some_and(|key| key != occ.ability.key) {
                continue;
            }
            let f = &occ.effects;
            out.insert(
                id,
                json!({
                    "effects":f,
                    "consumer":occ.ability.consumer,
                    "may_invalidate":join(&f.writes,&self.invalidated_by),
                    "may_be_invalidated_by":join(&f.depends_on,&self.writers),
                    "may_trigger":join(&f.emits,&self.listeners),
                    "may_be_triggered_by":join(&f.listens,&self.emitters)
                }),
            );
        }
        json!(out)
    }

    fn diff(&self, path: &Path) -> Value {
        #[derive(serde::Deserialize)]
        struct Snapshot {
            version: u8,
            occurrences: BTreeMap<String, Occurrence>,
        }
        let old: Snapshot =
            serde_json::from_slice(&std::fs::read(path).expect("missing analysis snapshot"))
                .expect("invalid analysis snapshot");
        assert_eq!(old.version, self.version, "incompatible analysis version");
        self.changes(&old.occurrences)
    }

    fn changes(&self, old: &BTreeMap<String, Occurrence>) -> Value {
        let added: Vec<_> = self
            .occurrences
            .keys()
            .filter(|k| !old.contains_key(*k))
            .collect();
        let removed: Vec<_> = old
            .keys()
            .filter(|k| !self.occurrences.contains_key(*k))
            .collect();
        let mut changed = BTreeMap::new();
        for (key, after) in &self.occurrences {
            let Some(before) = old.get(key) else { continue };
            // Scenario names and source file moves are evidence changes.
            let mut previous = before.ability.clone();
            previous.consumer.clone_from(&after.ability.consumer);
            previous.tests.clone_from(&after.ability.tests);
            if previous != after.ability
                || before.effects != after.effects
                || before.paths != after.paths
                || before.route != after.route
            {
                changed.insert(key, json!({"before":before,"after":after}));
            }
        }
        json!({"added":added,"removed":removed,"changed":changed})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::*;
    #[test]
    fn layer_rules_export_each_layered_write_with_its_own_inputs() {
        let mut a = super::super::tests::ability(Op::Read(Resource::Power, Need::AtMost));
        a.kind = "Minion".into();
        a.terms[0] = read(Role::Each, Resource::Power, Need::AtMost)
            .read_at(ReadAt::DuringConditionalControl)
            .layer(Layer::Control);
        a.terms.extend([
            read(Role::Source, Resource::Hand, Need::Present).local(),
            write(Role::Each, Resource::Control, Change::Replace)
                .until(Lifetime::SourcePresent)
                .layer(Layer::Control),
            write(Role::Each, Resource::Power, Change::Add)
                .until(Lifetime::SourcePresent)
                .layer(Layer::Power),
            write(Role::Source, Resource::Tapped, Change::Set),
            transfer(Role::Source, Resource::Realm, Resource::Banished, 1).layer(Layer::Replacement),
        ]);
        let mut report = Report::default();
        report.insert(a, super::super::Route::Native);
        assert_eq!(report.layer_rules(), "\
Synthetic#Cast/0\tMinion\tControl\tSourcePresent\tEach\tReplace\tControl\tEach:Power:AtMost:DuringConditionalControl\n\
Synthetic#Cast/0\tMinion\tPower\tSourcePresent\tEach\tAdd\tPower\t\n\
Synthetic#Cast/0\tMinion\tReplacement\tInstant\tSource\tTransfer\tRealm>Banished\t\n");
    }

    #[test]
    fn diff_keeps_operand_changes_and_ignores_evidence_moves() {
        let mut report = Report::default();
        let mut a = super::super::tests::ability(Op::Write(Resource::Power, Change::Add));
        a.terms[0].quantity = Some(Bounds {
            min: 1,
            max: Some(1),
        });
        report.insert(a.clone(), super::super::Route::Native);
        a.consumer = "moved".into();
        let mut next = Report::default();
        next.insert(a, super::super::Route::Native);
        assert_eq!(next.changes(&report.occurrences)["changed"], json!({}));
        let key = "Synthetic#Cast/0";
        next.occurrences.get_mut(key).unwrap().paths.push(crate::paths::Path {
            when: crate::paths::Condition::InvalidTarget,
            outcome: crate::paths::Outcome::Cancel,
        });
        assert!(next.changes(&report.occurrences)["changed"][key].is_object());
        next.occurrences.get_mut(key).unwrap().paths.clear();
        next.occurrences.get_mut(key).unwrap().ability.terms[0].quantity = Some(Bounds {
            min: 2,
            max: Some(2),
        });
        assert!(next.changes(&report.occurrences)["changed"][key].is_object());
    }
}
