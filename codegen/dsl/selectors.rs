//! Continuous modifiers use the engine's Selector and Grant directly.
//! The compiler only translates symbolic tribe names for the Rust and
//! historical review outputs. It never relies on the numeric mask layout.
use sorcery_engine::ongoing::{
    Area, Grant, Selector,
    tribes::{self, Filter, Tribes},
};
use std::fmt::Write;

pub(super) fn selector(grant: Grant) -> Selector {
    match grant {
        Grant::Control(selector, _) | Grant::Power(selector, _) => selector,
    }
}

fn members(group: Tribes) -> Vec<&'static str> {
    macro_rules! named {
        ($($name:ident),*) => { [$( (tribes::$name, stringify!($name)) ),*] };
    }
    let tribes = named!(
        Angel, Beast, Demon, Dragon, Faerie, Giant, Monster, Mortal, Spirit, Undead
    );
    let selected: Vec<_> = tribes
        .into_iter()
        .filter(|(ty, _)| group.or(*ty) == group)
        .collect();
    assert_eq!(
        selected.iter().map(|(ty, _)| *ty).reduce(Tribes::or),
        Some(group),
        "unknown or empty tribe group"
    );
    selected.into_iter().map(|(_, name)| name).collect()
}

pub(super) fn predicate(filter: Filter) -> String {
    let group = |g| members(g).join(" or ");
    match filter {
        Filter::Any(a) => group(a),
        Filter::Neither(a) => format!("excluding ({})", group(a)),
        Filter::Both(a, b) => format!("({}) and ({})", group(a), group(b)),
    }
}

// Use the same stable order for equivalent unions in emitted source.
fn group_source(group: Tribes) -> String {
    let mut source = String::new();
    for name in members(group) {
        let term = format!("crate::ongoing::tribes::{name}");
        if source.is_empty() {
            source = term;
        } else {
            write!(source, ".or({term})").unwrap();
        }
    }
    source
}

pub(super) fn emit(grant: Grant) -> String {
    let s = selector(grant);
    let mut out = String::from(match s.area {
        Area::Realm if s.minions => "minions()",
        Area::Realm => "crate::ongoing::units()",
        Area::Nearby => "nearby()",
        Area::OuterRowSites => "outer_row_sites()",
    });
    if s.other {
        out.push_str(".other()");
    }
    if s.allied {
        out.push_str(".allies()");
    }
    if s.minions && s.area != Area::Realm && s.subtype.is_none() {
        out.push_str(".minions()");
    }
    match s.subtype {
        None => {}
        Some(Filter::Any(types)) => {
            let names = members(types);
            if let [name] = names.as_slice() {
                write!(out, ".of_type({}_MINION_TYPE)", name.to_uppercase()).unwrap();
            } else {
                write!(
                    out,
                    ".filtered(crate::ongoing::tribes::Filter::Any({}))",
                    group_source(types)
                )
                .unwrap();
            }
        }
        Some(Filter::Both(a, b)) => write!(
            out,
            ".filtered(crate::ongoing::tribes::Filter::Both({}, {}))",
            group_source(a),
            group_source(b)
        )
        .unwrap(),
        Some(Filter::Neither(a)) => write!(
            out,
            ".filtered(crate::ongoing::tribes::Filter::Neither({}))",
            group_source(a)
        )
        .unwrap(),
    }
    match grant {
        Grant::Control(_, limit) => {
            if let Some(n) = limit {
                write!(out, ".power_at_most({n})").unwrap();
            }
            out.push_str(".control()");
        }
        Grant::Power(_, n) => write!(out, ".gain_power({n})").unwrap(),
    }
    out
}

/// The effect, its amount or limit, and who it applies to, for the Lean board model.
pub(super) fn board_rule(grant: Grant) -> String {
    let s = selector(grant);
    let effect = match grant {
        Grant::Power(_, n) => format!("power:{n}"),
        Grant::Control(_, limit) => format!("control:{}", limit.map_or("-".into(), |n| n.to_string())),
    };
    let types = match s.subtype {
        None => String::new(),
        Some(Filter::Any(types)) => members(types).join("+"),
        Some(filter) => panic!("add this filter to the Lean board model: {}", predicate(filter)),
    };
    let flags: Vec<_> = [(s.allied, "allied"), (s.other, "other"), (s.minions, "minions")]
        .into_iter().filter(|flag| flag.0).map(|flag| flag.1).collect();
    format!("{effect}:{:?}:{}:{types}:", s.area, flags.join("+"))
}

pub(super) fn review(grant: Grant) -> String {
    let s = selector(grant);
    let (effect, limit) = match grant {
        Grant::Power(_, n) => (format!("Power({n})"), None),
        Grant::Control(_, limit) => ("Control".into(), limit),
    };
    let area = match s.area {
        Area::Realm => "All",
        Area::Nearby => "Nearby",
        Area::OuterRowSites => "OuterRows",
    };
    let label = format!("{effect} {area} other={} allies={}", s.other, s.allied);
    if s.area == Area::OuterRowSites {
        return format!("Allies wrap vertically; {label}");
    }
    let tribe = s
        .subtype
        .map_or_else(|| "None".into(), |t| format!("Some({})", predicate(t)));
    format!("{label} {tribe} max={limit:?}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sorcery_engine::ongoing::{
        minions,
        tribes::{Beast, Faerie, Mortal},
    };

    #[test]
    fn combinations_preserve_the_predicate_and_normalize_equivalent_unions() {
        let render = |filter| emit(minions().filtered(filter).gain_power(2));
        let group = Beast.or(Faerie);
        let union = Filter::Any(group);
        let both = Filter::Both(group, Mortal);
        let excluding = Filter::Neither(group);
        assert_eq!(
            render(union),
            render(Filter::Any(Faerie.or(Beast).or(Beast)))
        );
        assert_eq!(predicate(union), "Beast or Faerie");
        assert_eq!(predicate(both), "(Beast or Faerie) and (Mortal)");
        assert_eq!(predicate(excluding), "excluding (Beast or Faerie)");
        assert!(render(union).contains("Filter::Any("));
        assert!(render(both).contains("Filter::Both("));
        assert!(render(excluding).contains("Filter::Neither("));
    }
}
