//! Check the ordered control fragment against compiled grants. Eligibility
//! (position, type and active source) is already decided in the model's counts.
use super::*;
use sorcery_engine::{
    cards::CardId,
    generated_cards::{CARDS, minion_grants},
    ongoing::{Area, Grant, minions, nearby},
};
use std::collections::BTreeSet;

fn exact(term: &Term) -> i32 {
    let bounds = term.quantity.expect("missing grant operand");
    assert_eq!(bounds.max, Some(bounds.min), "expected a fixed operand");
    bounds.min
}

fn is_grant(a: &Ability) -> bool {
    a.binding.split('+').any(|b| b == "minion_grants")
}

// Keep multiplicity so a second grant of the same amount cannot mask a
// missing write. Check every signed power and power-limited control grant.
fn operands(report: &Report) -> (BTreeSet<i32>, i32) {
    use Resource::{Control, Power};
    let mut expected = Vec::new();
    let mut eligible = BTreeSet::new();
    for card in CARDS {
        for &grant in minion_grants(CardId(card.id)) {
            let (s, layer, n, in_model) = match grant {
                Grant::Power(s, n) => {
                    (s, Layer::Power, n, n >= 0 && s == nearby().other().allies())
                }
                Grant::Control(s, Some(n)) => (s, Layer::Control, n, n == 1 && s == minions()),
                _ => continue,
            };
            let role = if s.allied { Role::Ally } else { Role::Each };
            let scope = match s.area {
                Area::Realm => Scope::Realm,
                Area::Nearby => Scope::Nearby,
                Area::OuterRowSites => Scope::OuterRows,
            };
            let key = (card.name, layer, role, scope, i32::from(n));
            expected.push(key);
            if in_model {
                eligible.insert(key);
            }
        }
    }
    let mut observed = Vec::new();
    let mut bonuses = BTreeSet::new();
    let mut threshold = None;
    let groups = report.layer_cycles();
    for (id, row) in &report.occurrences {
        let a = &row.ability;
        let grant = is_grant(a);
        for (output, write) in a.terms.iter().enumerate() {
            assert_eq!(
                write.exact_at == Some(ExactAt::PowerContribution),
                grant && write.op == Op::Write(Power, Change::Add),
                "incorrect power contribution boundary on {id}"
            );
            if !grant {
                continue;
            }
            let inputs = || {
                a.layer_dependencies()
                    .filter(|d| d.output == output)
                    .map(|d| &a.terms[d.input])
            };
            let (layer, operand) = match write.op {
                Op::Write(Power, Change::Add) => {
                    if write.role == Role::Ally {
                        for role in [Role::Source, Role::Ally] {
                            assert!(
                                inputs().any(|r| r.role == role
                                    && r.op == Op::Read(Control, Need::Present)
                                    && r.layer == Some(Layer::Power)
                                    && r.read_at == Some(ReadAt::BeforeConditionalControl)),
                                "missing prior allegiance read on {id}"
                            );
                        }
                    }
                    (Layer::Power, write)
                }
                Op::Write(Control, Change::Replace) => {
                    // Only power-limited control participates in the fragment.
                    let Some(limit) = inputs()
                        .find(|r| r.role == write.role && r.op == Op::Read(Power, Need::AtMost))
                    else {
                        continue;
                    };
                    assert_eq!(
                        limit.read_at,
                        Some(ReadAt::DuringConditionalControl),
                        "{id}"
                    );
                    assert_eq!(limit.layer, Some(Layer::Control), "{id}");
                    (Layer::Control, limit)
                }
                _ => continue,
            };
            assert_eq!(write.layer, Some(layer), "{id}");
            assert_eq!(write.duration, Lifetime::SourcePresent, "{id}");
            // Power contributions independent of control need no allegiance feedback edge.
            if layer == Layer::Control || write.role == Role::Ally {
                assert!(
                    groups.iter().any(|g| g.resources.contains(&Control)
                        && g.resources.contains(&Power)
                        && g.occurrences.contains(id.as_str())),
                    "missing control-power cycle on {id}"
                );
            }
            let n = exact(operand);
            let key = (a.card.as_str(), layer, write.role, write.scope, n);
            observed.push(key);
            if eligible.contains(&key) {
                if layer == Layer::Power {
                    bonuses.insert(n);
                } else {
                    threshold = Some(n);
                }
            }
        }
    }
    observed.sort_unstable();
    expected.sort_unstable();
    assert_eq!(observed, expected, "IR and runtime grants disagree");
    assert!(!bonuses.is_empty(), "missing nearby allied power grant");
    (
        bonuses,
        threshold.expect("missing threshold-one control grant"),
    )
}

fn grant_terms(report: &mut Report) -> impl Iterator<Item = &mut Term> {
    report
        .occurrences
        .values_mut()
        .filter(|r| is_grant(&r.ability))
        .flat_map(|r| &mut r.ability.terms)
}

#[test]
fn projected_grants_match_runtime() {
    let (_, report) = catalogue_report();
    operands(&report);
}

#[test]
#[should_panic(expected = "missing prior allegiance read")]
fn the_control_contract_rejects_a_live_ally_read() {
    let (_, mut report) = catalogue_report();
    let read = grant_terms(&mut report)
        .find(|t| {
            t.role == Role::Ally
                && t.layer == Some(Layer::Power)
                && t.read_at == Some(ReadAt::BeforeConditionalControl)
        })
        .unwrap();
    read.read_at = Some(ReadAt::Current);
    operands(&report);
}

#[test]
#[should_panic(expected = "missing prior allegiance read")]
fn the_control_contract_rejects_a_disconnected_source() {
    let (_, mut report) = catalogue_report();
    let read = grant_terms(&mut report)
        .find(|t| {
            t.role == Role::Source
                && t.layer == Some(Layer::Power)
                && t.read_at == Some(ReadAt::BeforeConditionalControl)
        })
        .unwrap();
    read.layer = None;
    read.local_read = true;
    operands(&report);
}

// Other cards still link power and control, so the grant itself goes missing.
#[test]
#[should_panic(expected = "IR and runtime grants disagree")]
fn the_control_contract_rejects_a_disconnected_limit() {
    let (_, mut report) = catalogue_report();
    let limit = grant_terms(&mut report)
        .find(|t| t.op == Op::Read(Resource::Power, Need::AtMost))
        .unwrap();
    limit.layer = None;
    limit.local_read = true;
    operands(&report);
}

#[test]
#[should_panic(expected = "IR and runtime grants disagree")]
fn the_control_contract_rejects_a_missing_grant() {
    let (_, mut report) = catalogue_report();
    let write = grant_terms(&mut report)
        .find(|t| t.role == Role::Ally && t.op == Op::Write(Resource::Power, Change::Add))
        .unwrap();
    write.role = Role::Each;
    operands(&report);
}

#[test]
#[should_panic(expected = "IR and runtime grants disagree")]
fn the_power_contract_rejects_an_inverted_penalty() {
    let (_, mut report) = catalogue_report();
    let penalty = grant_terms(&mut report)
        .find(|t| t.op == Op::Write(Resource::Power, Change::Add) && exact(t) < 0)
        .unwrap();
    let magnitude = -exact(penalty);
    *penalty = penalty.clone().n(magnitude);
    operands(&report);
}

#[test]
#[should_panic(expected = "incorrect power contribution boundary")]
fn the_power_contract_rejects_an_unrelated_tag() {
    let (_, mut report) = catalogue_report();
    let control = grant_terms(&mut report)
        .find(|t| t.op == Op::Write(Resource::Control, Change::Replace))
        .unwrap();
    control.exact_at = Some(ExactAt::PowerContribution);
    operands(&report);
}

/// `power-control.txt` holds the Lean results for a bonus of 1 and a threshold
/// of 1. The `power_control_rows` comparison in `tests/lean` checks those rows.
#[test]
fn compiled_grants_match_the_power_control_fixture() {
    let (_, report) = catalogue_report();
    let (bonuses, limit) = operands(&report);
    // Other eligible amounts can coexist without changing the fixture's scenarios.
    assert!(bonuses.contains(&1), "no compiled nearby power grant matches the gameplay trace");
    assert_eq!(limit, 1, "the compiled control threshold differs from the gameplay trace");
}
