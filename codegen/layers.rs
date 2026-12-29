//! Compile continuous contributions once. Each query receives just its own
//! typed column, so evaluation never walks an unrelated rule list.
use super::{Card, Slots};
use std::{collections::HashMap, fmt::Write};
#[path = "layer_ops.rs"]
#[allow(dead_code)]
pub(super) mod ops;
use ops::{
    BearerPower::*, ChargeRule::*, MarkLoss::*, PositionPower::*, StaticPowerRule::*,
    TerrainPower::*, WardBenefit::*, *,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Affinity {
    Air,
    Earth,
    Fire,
    Water,
}
use Affinity::*;
#[derive(Clone, Copy, Debug)]
pub(super) enum Rule {
    Static(StaticPowerRule),
    Charge(ChargeRule),
    Loss(MarkLoss),
    Position(PositionPower),
    Ward(WardBenefit),
    Terrain(TerrainPower),
    Bearer(BearerPower),
    NearbyCopies(&'static str, bool),
    BuriedCopies(&'static str),
    Caster(Affinity, i16),
    ImmobileBelow(i16),
    MultiplyThisTurn(i16),
    FlyingMinion(u8),
    MinionTravel,
    BearerLethal,
    Unmodifiable,
    UnmodifiableExceptWards,
    SilenceArea,
    SilenceBearer,
    SilenceAndLockBearer,
    GroundOthers,
    ControlBearerSite,
    ProtectBearerFromMagic,
    RequireAdjacentCaster,
    SilenceOthersByTimestamp,
    ConvertAlliedTypes,
    DisableAboveWhenBurrowed,
    RemoveEvil,
}
use Rule::*;

#[path = "dsl/families/layers.rs"]
mod layers_rules;
use layers_rules::RULES;

pub(super) fn contributions(card: &Card) -> impl Iterator<Item = (&'static str, Rule)> + '_ {
    RULES.iter().filter_map(move |&(kind, text, rule)| {
        if kind != card.kind {
            return None;
        }
        let matched = match rule {
            SilenceOthersByTimestamp => card.text == text,
            _ => {
                card.text == text
                    || card.text.lines().any(|l| {
                        let line = l.strip_prefix("UPDATED: ").unwrap_or(l);
                        line == text
                            || (text.ends_with('.')
                                && line
                                    .strip_prefix(text)
                                    .is_some_and(|rest| rest.starts_with(' ')))
                    })
            }
        };
        matched.then_some((text, rule))
    })
}

pub(super) fn for_clause(slots: &Slots, clause: &str) -> Option<Rule> {
    // Review ledger fields containing quotes are TSV-escaped.
    let decoded;
    let clause = if let Some(inner) = clause.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        decoded = inner.replace("\"\"", "\"");
        &decoded[..]
    } else {
        clause
    };
    let (_, rule) = slots.layers.iter().copied().find(|(text, _)| {
        *text == clause
            || text
                .strip_prefix(clause)
                .is_some_and(|s| s.starts_with(", "))
            || text.strip_suffix(clause).is_some_and(|s| s.ends_with(", "))
    })?;
    Some(rule)
}

pub(super) fn projection(slots: &Slots, clause: &str) -> Option<(String, &'static str)> {
    let rule = for_clause(slots, clause)?;
    Some((
        format!("{rule:?}"),
        match rule {
            Position(_) => "position_power_rule",
            Ward(_) => "ward_benefit",
            Terrain(_) => "terrain_power",
            Loss(_) => "mark_loss_rule",
            Charge(_) => "charge_rule",
            Static(_) => "static_power_rule",
            Bearer(_) => "bearer_power",
            Caster(..) => "elemental_bearer_spellcaster + bearer_power",
            NearbyCopies(..) | BuriedCopies(_) => "named_power",
            MultiplyThisTurn(_) => "turn_power_factor",
            MinionTravel | BearerLethal | FlyingMinion(_) => "bearer_keywords",
            _ => "continuous_properties",
        },
    ))
}

pub(super) fn emit(out: &mut String, cards: &[Card], slots: &[Slots], index: &HashMap<&str, usize>) {
    out.push_str("\npub(crate) mod layer_ops {\n");
    out.push_str(include_str!("layer_ops.rs"));
    out.push_str("}\nuse layer_ops::*;\n");
    let rows: Vec<_> = slots
        .iter()
        .enumerate()
        .flat_map(|(id, slot)| slot.layers.iter().map(move |&(_, r)| (id, r)))
        .collect();
    macro_rules! column {
        ($name:ident, $ty:literal, $fallback:literal, $($pat:pat => $expr:expr),+) => {{
            writeln!(out,"pub(crate) fn {}(card: CardId) -> {} {{\n    match card.0 {{",stringify!($name),$ty).unwrap();
            let mut previous = None;
            for &(id,rule) in &rows {
                let value = match rule { $($pat => $expr,)+ _ => continue };
                assert_ne!(previous,Some(id),"duplicate {} on {}",stringify!($name),cards[id].name);
                previous = Some(id);
                writeln!(out,"        {id} => {value}, // {}",cards[id].name).unwrap();
            }
            writeln!(out,"        _ => {},\n    }}\n}}",$fallback).unwrap();
        }};
    }
    column!(bearer_power,"BearerPower","BearerPower::Fixed(0)", Bearer(p) => format!("BearerPower::{p:?}"), Caster(_,n) => format!("BearerPower::Fixed({n})"));
    column!(named_power,"Option<crate::ecs::layers::NamedPower>","None",
        NearbyCopies(name,shares_name) => format!("Some(crate::ecs::layers::NamedPower::Nearby {{ name: CardId({}), shares_name: {shares_name} }})",index[name]),
        BuriedCopies(name) => format!("Some(crate::ecs::layers::NamedPower::Cemetery(CardId({})))",index[name]));
    column!(position_power_rule,"Option<PositionPower>","None", Position(p) => format!("Some(PositionPower::{p:?})"));
    column!(mark_loss_rule,"Option<MarkLoss>","None", Loss(p) => format!("Some(MarkLoss::{p:?})"));
    column!(static_power_rule,"Option<StaticPowerRule>","None", Static(p) => format!("Some(StaticPowerRule::{p:?})"));
    column!(charge_rule,"Option<ChargeRule>","None", Charge(p) => format!("Some(ChargeRule::{p:?})"));
    column!(ward_benefit,"Option<WardBenefit>","None", Ward(p) => format!("Some(WardBenefit::{p:?})"));
    column!(terrain_power,"Option<TerrainPower>","None", Terrain(p) => format!("Some(TerrainPower::{p:?})"));
    column!(elemental_bearer_spellcaster,"Option<crate::cards::Element>","None", Caster(e,_) => format!("Some(crate::cards::Element::{e:?})"));
    out.push_str("pub(crate) fn bearer_keywords(card: CardId, is_minion: bool) -> u32 {\n    match card.0 {\n");
    for &(id, rule) in &rows {
        let arm = match rule {
            FlyingMinion(_) => " if is_minion => Keywords::AIRBORNE",
            MinionTravel => {
                " if is_minion => Keywords::BURROWING | Keywords::SUBMERGE | Keywords::VOIDWALK"
            }
            BearerLethal => " => Keywords::LETHAL",
            _ => continue,
        };
        writeln!(out, "        {id}{arm}, // {}", cards[id].name).unwrap();
    }
    out.push_str("        _ => 0,\n    }\n}\nimpl CardId {\n");
    macro_rules! property {
        ($name:ident, $rule:pat) => {{
            let group = rows
                .iter()
                .filter_map(|&(id, rule)| matches!(rule, $rule).then(|| id.to_string()))
                .collect::<Vec<_>>()
                .join(" | ");
            assert!(!group.is_empty(), "missing {}", stringify!($name));
            writeln!(
                out,
                "    pub(crate) fn {}(self) -> bool {{ matches!(self.0, {group}) }}",
                stringify!($name)
            )
            .unwrap();
        }};
    }
    property!(silences_area, SilenceArea);
    property!(grounds_other_minions, GroundOthers);
    property!(resists_modification, Unmodifiable | UnmodifiableExceptWards);
    property!(accepts_wards_only, UnmodifiableExceptWards);
    property!(locks_bearer_modifiers, SilenceAndLockBearer);
    property!(silences_bearer, SilenceAndLockBearer | SilenceBearer);
    property!(controls_bearer_site, ControlBearerSite);
    property!(silences_by_timestamp, SilenceOthersByTimestamp);
    property!(requires_adjacent_spellcaster, RequireAdjacentCaster);
    property!(protects_from_magic, ProtectBearerFromMagic);
    property!(removes_evil, RemoveEvil);
    property!(converts_allied_types, ConvertAlliedTypes);
    property!(disables_above_when_burrowed, DisableAboveWhenBurrowed);
    out.push_str("}\n");
    column!(immobile_below,"Option<i16>","None", ImmobileBelow(n) => format!("Some({n})"));
    column!(bearer_steps,"u8","0", FlyingMinion(n) => n);
    column!(turn_power_factor,"i16","1", MultiplyThisTurn(n) => n);
}

#[test]
fn continuous_rules_follow_the_instruction_across_printings() {
    for &(kind, text, rule) in RULES {
        let mut card: Card = serde_json::from_value(serde_json::json!({
            "name": "Synthetic", "type": kind, "text": text, "keywords": {}, "script": {}
        })).unwrap();
        let expected = format!("{rule:?}");
        for name in ["First printing", "Other printing"] {
            card.name = name.into();
            assert_eq!(projection(&super::instructions(&card), text).unwrap().0, expected, "{text}");
        }
        card.kind.clear();
        assert!(projection(&super::instructions(&card), text).is_none());
    }
}
