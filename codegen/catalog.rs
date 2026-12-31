use sorcery_engine::cards::Keywords;
use sorcery_engine::ongoing::{Grant, minions, nearby, outer_row_sites, tribes::{Filter, Demon, Mortal, Undead}};
#[path = "dsl/selectors.rs"]
mod selectors;
use crate::dsl::{cards, printed::{Evidence::Explicit, instruction, matches_clause, PaidToken, SimpleGenesis}};
#[path = "aim.rs"]
mod aim;
#[cfg(test)]
#[path = "compound.rs"]
mod compound;
#[path = "delayed.rs"]
mod delayed;
use super::declarations::resolutions::{DEFINITIONS, ops::Program};
use crate::dsl::{LOOK_RULES, SEQUENCES};
use super::declarations::{CastRule, MINION_CAST, MARKED_CAST};
use super::declarations::{Adjacent, Condition, Keyword, ZERO_UNLESS_ADJACENT, CONDITIONAL_KEYWORDS};
use super::{Card, Value};
use regex::Regex;
use std::{
    collections::{BTreeSet, HashMap},
    fmt::Write,
};

pub const ELEMENTS: [&str; 4] = ["air", "earth", "fire", "water"];
pub fn thresholds(value: &Value) -> String {
    format_affinity(ELEMENTS.map(|k| value[k].as_u64().unwrap_or(0)))
}
pub fn format_affinity(values:[u64;4])->String {
    let fields = std::array::from_fn::<_,4,_>(|i|format!("{}: {}", ELEMENTS[i], values[i]));
    format!("Thresholds {{ {} }}", fields.join(", "))
}
use super::declarations::{no_printed_tribes, element_mask, token};
pub fn set(v: &Value) -> bool {
    !v.is_null() && v != false && v != 0 && v != ""
}
const KEYWORDS: &[(&str, u32)] = &[
    ("airborne", Keywords::AIRBORNE),
    ("burrowing", Keywords::BURROWING),
    ("submerge", Keywords::SUBMERGE),
    ("voidwalk", Keywords::VOIDWALK),
    ("charge", Keywords::CHARGE),
    ("immobile", Keywords::IMMOBILE),
    ("lethal", Keywords::LETHAL),
    ("stealth", Keywords::STEALTH),
    ("ward", Keywords::WARD),
    ("strikeFirst", Keywords::STRIKE_FIRST),
    ("lance", Keywords::LANCE),
    ("spellcaster", Keywords::SPELLCASTER),
    ("waterbound", Keywords::WATERBOUND),
    ("landbound", Keywords::LANDBOUND),
];

fn keywords(card: &Card) -> u32 {
    let mut bits = 0;
    for &(key, mask) in KEYWORDS {
        if set(&card.keywords[key]) {
            bits |= mask
        }
    }
    for (bit, key) in [
        (Keywords::MAGIC_PROTECTED, crate::dsl::traits::Property::MagicProtected),
        (Keywords::CANT_DROP, crate::dsl::traits::Property::CantDrop),
        (Keywords::UNIT_CANT_DROP, crate::dsl::traits::Property::UnitCantDrop),
        (Keywords::BLOCKS_CARRYING_HERE, crate::dsl::traits::Property::BlocksCarryingHere),
        (Keywords::AURA_PREVENTS_DROP, crate::dsl::traits::Property::AurasPreventDrop),
        (Keywords::STEALS_CARRIED, crate::dsl::traits::Property::StealsCarried),
        (Keywords::IMMUNE_TO_FORCED_MOVEMENT, crate::dsl::traits::Property::Immovable),
        (Keywords::BEARER_TRUESIGHT, crate::dsl::traits::Property::BearerTruesight),
        (Keywords::CANNOT_ATTACK_SITES, crate::dsl::traits::Property::CantAttackSites),
        (Keywords::CANNOT_DEFEND, crate::dsl::traits::Property::CantDefendEver),
        (Keywords::CANNOT_MOVE_TO_DEFEND, crate::dsl::traits::Property::CantDefend),
        (Keywords::CANNOT_BE_DEFENDED, crate::dsl::traits::Property::CantBeDefended),
        (Keywords::CANNOT_INTERCEPT, crate::dsl::traits::Property::CantIntercept),
    ] {
        if card.has(key) {
            bits |= bit
        }
    }
    if ["Demon", "Undead", "Monster"]
        .iter()
        .any(|t| card.subtype(t))
    {
        bits |= Keywords::EVIL
    }
    if card.subtype("Automaton") {
        bits |= Keywords::AUTOMATON
    }
    if card.kind=="Minion" && card.text=="May carry any number of allied minions." {
        bits |= Keywords::CARRIES_ALLIED_MINIONS
    }
    if card.kind == "Minion" && has!(&card.text, r"(?:^|[,\n]\s*)May carry an ally\.(?:\n|$)") {
        bits |= Keywords::CARRIES_ONE_ALLY
    }
    bits
}
const MINION_TRIBES: [&str; 10] = [
    "Faerie", "Undead", "Mortal", "Beast", "Monster", "Angel", "Demon", "Giant", "Spirit", "Dragon",
];

fn minion_types(out: &mut String, cards: &[Card]) {
    let types: BTreeSet<_> = cards
        .iter()
        .filter(|c| c.kind == "Minion" || c.subtype("Automaton"))
        .flat_map(|c| &c.subtypes)
        .collect();
    assert!(types.len() <= 32);
    let bit = |s: &str| {
        types
            .iter()
            .position(|t| t.as_str() == s)
            .map(|i| 1u32 << i)
    };
    for name in MINION_TRIBES {
        writeln!(
            out,
            "\npub(crate) const {}_MINION_TYPE: u32 = {};",
            name.to_uppercase(),
            bit(name).expect("required minion type")
        )
        .unwrap()
    }
    writeln!(
        out,
        "\npub(crate) const ALL_MINION_TYPES: u32 = {};",
        (1u64 << types.len()) - 1
    )
    .unwrap();
    out.push_str("pub(crate) static MINION_TYPES: [u32; CARD_COUNT] = {\n    let mut types = [0; CARD_COUNT];\n");
    for (id, c) in cards.iter().enumerate() {
        if no_printed_tribes(c) {
            continue;
        }
        let mask = c
            .subtypes
            .iter()
            .filter_map(|s| bit(s))
            .fold(0, |a, b| a | b);
        if mask != 0 {
            writeln!(out, "    types[{id}] = {mask}; // {}", c.name).unwrap()
        }
    }
    out.push_str("    types\n};\n");
}
fn definitions(cards: &[Card]) -> String {
    let mut out = String::from(
        "// @generated by sorcery-codegen — do not edit manually.\nuse crate::cards::{CardDef, CardId, CardType, Elements, Keywords, Rarity, Thresholds};\nuse crate::grid::Region;\n",
    );
    writeln!(
        out,
        "\npub const CARD_COUNT: usize = {};\n\npub static CARDS: &[CardDef] = &[",
        cards.len()
    )
    .unwrap();
    for (id, c) in cards.iter().enumerate() {
        let kind = &c.kind;
        assert!(matches!(
            kind.as_str(),
            "Avatar" | "Minion" | "Artifact" | "Magic" | "Aura" | "Site"
        ));
        let rarity = c.rarity.as_deref().unwrap_or("Ordinary");
        assert!(matches!(
            rarity,
            "Ordinary" | "Exceptional" | "Elite" | "Unique"
        ));
        let water = kind == "Site"
            && (c.thresholds["water"].as_u64().unwrap_or(0) > 0
                || c.elements.iter().any(|e| e == "Water"));
        writeln!(out,"    CardDef {{ id: {id}, name: {:?}, card_type: CardType::{kind}, rarity: Rarity::{rarity}, cost: {:?}, attack: {:?}, defence: {:?}, life: {:?}, elements: Elements({}), thresholds: {}, keywords: Keywords({}), movement: {}, ranged: {}, is_water_site: {water}, is_token: {}, is_monument: {}, sets: &{:?} }},",c.name,c.cost,c.attack,c.defence,c.life,element_mask(c),thresholds(&c.thresholds),keywords(c),c.keywords["movement"].as_u64().unwrap_or(0),c.keywords["ranged"].as_u64().unwrap_or(0),token(c),c.subtype("Monument"),c.sets).unwrap();
    }
    out.push_str("];\n");
    out
}
fn ids<T>(cards: &[T], matches: impl Fn(&T) -> bool) -> String {
    cards
        .iter()
        .enumerate()
        .filter(|(_, c)| matches(c))
        .map(|(i, _)| i.to_string())
        .collect::<Vec<_>>()
        .join(" | ")
}
// A combined Genesis & Deathrite already fires on death. References to
// another card's Genesis do not grant an ability to the referring card.
pub(super) fn has_standalone_genesis(card: &Card) -> bool {
    card.kind == "Minion" && card.text.split(['\n', '.']).any(|line| {
        let line = line.trim_start();
        line.starts_with("Genesis →") || line.starts_with("Genesis ->")
    })
}

cards::register! {
    SITE_GENESIS_SIMPLE_RULES: (crate::dsl::printed::SimpleGenesis, &str) => genesis_simple;
    REACTIVATE_DESERT_GENESIS_TEXTS: &str => reactivate_desert_genesis_text;
    PAID_TOKENS: (&str, crate::dsl::printed::PaidToken) => paid_token;
    TEMPORARY_AFFINITIES: (&str, [u8; 4]) => temporary_affinity;
    NEXT_CASTS: (&str, SiteFilter) => next_cast;
    GRANTS: (&str, Grant) => grant | control_grant;
    SEASONAL_RIVER_CLAUSES: &str => seasonal_river_clause;
    SITE_INCOME_RULES: (SiteIncome, &str) => income;
}

const REACTIVATE_DESERT_GENESIS_TEXT: &str = REACTIVATE_DESERT_GENESIS_TEXTS[0];

fn paid_token_rule(c: &Card) -> Option<PaidToken> {
    if c.kind != "Site" {
        return None;
    }
    if let Some((_,token)) = PAID_TOKENS.iter().find(|(line,_)| c.text == *line) {
        return Some(*token);
    }
    if c.text == "Genesis → You may pay (1) to conjure a Lance token here." {
        return Some(PaidToken::Lance);
    }
    let body = c
        .text
        .strip_prefix("Genesis → You may pay (1) to summon a ")
        .or_else(|| c.text.strip_prefix("Genesis → You may pay ① to summon a "))?;
    let token = body.strip_suffix(" token here.")?;
    match token {
        "Foot Soldier" => Some(PaidToken::FootSoldier),
        "Frog" => Some(PaidToken::Frog),
        "Skeleton" => Some(PaidToken::Skeleton),
        _ => None,
    }
}

fn temp_genesis_affinity_rule(c: &Card) -> Option<[u64;4]> {
    if c.kind != "Site" {
        return None;
    }
    if let Some((_,pips)) = TEMPORARY_AFFINITIES.iter().find(|(line,_)| c.text == *line) {
        return Some(pips.map(u64::from));
    }
    let pips = c
        .text
        .strip_prefix("Genesis → Provides ")?
        .strip_suffix(" this turn.")?;
    if pips.is_empty() || !pips.chars().all(|ch| matches!(ch, '(' | ')' | 'A' | 'E' | 'F' | 'W')) {
        return None;
    }
    let mut rem = pips;
    while !rem.is_empty() {
        rem = rem
            .strip_prefix("(A)")
            .or_else(|| rem.strip_prefix("(E)"))
            .or_else(|| rem.strip_prefix("(F)"))
            .or_else(|| rem.strip_prefix("(W)"))?;
    }
    Some(['A','E','F','W'].map(|ch|pips.matches(ch).count() as u64))
}

fn sites(out: &mut String, slots: &[Slots]) {
    for (index, &(rule, _)) in SITE_GENESIS_SIMPLE_RULES.iter().enumerate() {
        let group = slots.iter().enumerate().filter(|(_, slot)| slot.simple_genesis.is_some_and(|r| r.index == index))
            .map(|(id, _)| id.to_string()).collect::<Vec<_>>();
        if !group.is_empty() {
            writeln!(out, "        {} => Some(Rule::{rule}),", group.join(" | ")).unwrap()
        }
    }
    for filter in [SiteFilter::Beast, SiteFilter::Evil] {
        let group = slots.iter().enumerate().filter(|(_, slot)| slot.sources.iter()
            .any(|(_, b)| *b == Bound::NextCast(filter))).map(|(id, _)| id.to_string()).collect::<Vec<_>>();
        assert!(!group.is_empty(), "missing site grant {filter:?}");
        writeln!(out, "        {} => Some(Rule::NextCast(crate::casting::destination_grant::SiteFilter::{filter:?})),", group.join(" | ")).unwrap();
    }
}
#[derive(Debug)]
struct SpellRestriction {
    permitted: Vec<&'static str>,
    excluded: Option<&'static str>,
    rarity: Option<&'static str>,
}

impl SpellRestriction {
    fn bind(card: &Card) -> Option<Self> {
        if !card.unit() {
            return None;
        }
        let k = &card.keywords;
        let element = |value: &Value| {
            ELEMENTS.into_iter().find(|&e| value == e)
                .unwrap_or_else(|| panic!("invalid spellcaster element on {}: {value}", card.name))
        };
        let mut permitted = k["spellcasterElements"].as_array().into_iter().flatten()
            .map(element).collect::<Vec<_>>();
        if permitted.is_empty() && k["spellcasterElement"].is_string() {
            permitted.push(element(&k["spellcasterElement"]));
        }
        let excluded = k["spellcasterExclude"].is_string().then(|| element(&k["spellcasterExclude"]));
        let rarity = k["spellcasterExcludeRarity"].as_str().map(|r| {
            ["Ordinary", "Exceptional", "Elite", "Unique"].into_iter().find(|&name| r == name)
                .unwrap_or_else(|| panic!("invalid spellcaster rarity on {}: {r}", card.name))
        });
        if permitted.is_empty() && excluded.is_none() && rarity.is_none() {
            return None;
        }
        Some(Self { permitted, excluded, rarity })
    }

    fn emit(&self) -> String {
        let mut checks = vec![];
        if !self.permitted.is_empty() {
            checks.push(self.permitted.iter().map(|el| format!("spell.thresholds.{el} > 0"))
                .collect::<Vec<_>>().join(" || "));
        }
        if let Some(e) = self.excluded {
            checks.push(format!("spell.thresholds.{e} == 0"));
        }
        if let Some(r) = self.rarity {
            checks.push(format!("spell.rarity != Rarity::{r}"));
        }
        if checks.len() == 1 { checks.pop().unwrap() }
        else { format!("({})", checks.join(") && (")) }
    }
}

impl Card {
    fn unit(&self) -> bool {
        matches!(self.kind.as_str(), "Minion" | "Avatar")
    }
    fn clause(&self, s: &str) -> bool {
        self.text.lines().any(|l| l == s)
    }
}
// Lookup tables are derived from catalog metadata and individual printed clauses.
fn rows(out: &mut String, cards: &[Card], mut rule: impl FnMut(&Card) -> Option<String>) {
    for (id, c) in cards.iter().enumerate() {
        if let Some(value) = rule(c) {
            writeln!(out, "        {id} => {value}, // {}", c.name).unwrap()
        }
    }
}
fn grant(card: &Card, line: &str) -> Option<Grant> {
    if line == super::declarations::VERTICAL_WRAP_CLAUSE {
        return Some(outer_row_sites().other().allies().gain_power(1));
    }
    let mut bound = None;
    for &(printed, mut grant) in GRANTS {
        let amount = match &mut grant {
            Grant::Power(_, n) | Grant::Control(_, Some(n)) => Some(n),
            _ => None,
        };
        if let Some(n) = amount {
            let Some(value) = crate::dsl::printed::number_in(printed, *n, line) else { continue };
            *n = value.unwrap_or_else(|_| panic!("review ongoing effect on {}: {line}", card.name));
        } else if printed != line {
            continue;
        }
        assert!(bound.replace(grant).is_none_or(|other| other == grant),
            "conflicting grants on {}: {line}", card.name);
    }
    bound
}

/// The typed ongoing effects of a permanent, for the Lean board model. Each is
/// `effect:amount:area:flags:types:element`, and stands for one layered write.
pub(super) fn board_rules(card: &Card, slot: &Slots) -> Vec<String> {
    use crate::declarations::{PermanentStaticRuleSpec::DisableFaeriesHere, SiteAuraStaticRuleSpec::DisableSurfacePermanents};
    use crate::dsl::printed::AuraFieldRule::*;
    use core_plans::ops::AreaSilence;
    use equipment_rule::EquipmentRule;
    use layers::ops::{BearerPower::*, StaticPowerRule::*};
    let mut rules = vec![];
    if card.kind == "Minion" {
        rules.extend(slot.sources.iter().filter_map(|(_, bound)| match bound {
            Bound::Grant(grant) => Some(selectors::board_rule(*grant)),
            _ => None,
        }));
    }
    let mut rule = |rule: &str| rules.push(rule.to_owned());
    // Printings that share the sentence each match it.
    if slot.layers.iter().any(|(_, layer)| matches!(layer, layers::Rule::SilenceOthersByTimestamp)) {
        rule("silence:-:Nearby:other+minions::");
    }
    for (_, layer) in &slot.layers {
        match layer {
            layers::Rule::SilenceArea => rule("silence:-:Here:minions::"),
            layers::Rule::Bearer(Fixed(n)) | layers::Rule::Caster(_, n) => rule(&format!("power:{n}:Bearer:::")),
            layers::Rule::Bearer(ElementCount) => rule("power-per-element:-:Bearer:::"),
            layers::Rule::Static(UncontestedNearbyAllies) => rule("power:1:Nearby:allied+uncontested::"),
            layers::Rule::Static(NearbyOrdinaryAlliesOfOrdinaryBearer) =>
                rule("power:1:Nearby:allied+ordinary+lent+ordinary-bearer::"),
            _ => {}
        }
    }
    // Neither names Avatars, and an Avatar can't be silenced or disabled otherwise.
    match slot.equipment {
        Some((_, EquipmentRule::SilenceAndReattach)) => rule("silence:-:Bearer:minions::"),
        Some((_, EquipmentRule::DisableBearer { .. })) => rule("disable:-:Bearer:minions::"),
        _ => {}
    }
    if slot.printed.permanent_static.is_some_and(|r| r.op == DisableFaeriesHere) {
        rule("disable:-:Here:minions:Faerie:");
    }
    if slot.printed.site_aura_static.is_some_and(|r| r.op == DisableSurfacePermanents) {
        rule("disable:-:Here:minions+artifacts::");
    }
    match slot.printed.aura_field.map(|r| r.op) {
        Some(AlliedEarthBuff) => rule("power:1:Here:allied+minions::Earth"),
        Some(AlliedFireBuff) => rule("power:1:Here:allied+minions::Fire"),
        Some(AlliedEvilBuff) => rule("power:1:Here:allied+minions:Undead+Demon+Monster:"),
        Some(MidsummerFaerieMortal) => {
            rule("disable:-:Here:minions:Mortal:");
            rule("power-for-each-Mortal:-:Here:minions:Faerie:");
        }
        _ => {}
    }
    if let Some((.., AreaSilence::Affected { sites, artifacts })) = core_plans::bind(card, core_plans::AREA_SILENCE) {
        if *sites { rule("silence:-:Here:sites::"); }
        if *artifacts { rule("silence:-:Here:artifacts::"); }
    }
    rules
}

/// Whether the card always occupies a 2x2 area.
pub(super) fn occupies_square(card: &Card) -> bool {
    matches!(core_plans::bind(card, core_plans::BODY_SHAPE), Some((.., core_plans::ops::BodyShape::SquareTwoByTwo)))
}

pub(super) fn ongoing_grants(out: &mut String, cards: &[Card], slots: &[Slots]) {
    out.push_str("\npub fn minion_grants(card: CardId) -> &'static [crate::ongoing::Grant] {\n    use crate::ongoing::{nearby, minions, outer_row_sites};\n    match card.0 {\n");
    for (id, (c, slot)) in cards.iter().zip(slots).enumerate() {
        if c.kind != "Minion" { continue; }
        let mut grants: Vec<_> = slot.sources.iter().filter_map(|(_, b)| match b {
            Bound::Grant(g) => Some(*g), _ => None,
        }).collect();
        if grants.is_empty() && !c.text.lines().any(|l| crate::effects::single_draw(l).is_some()) { continue; }
        for (i, line) in c.text.lines().enumerate() {
            if line.is_empty() || slot.sources.iter().any(|(n,_)| *n == i)
                || crate::effects::single_draw(line).is_some()
                || printed_attributes(c, line).is_some() { continue; }
            panic!("review companion clause on {}: {line}", c.name);
        }
        if grants.is_empty() { continue; }
        grants.sort_by_key(|g| matches!(g, Grant::Power(..)));
        let list = grants.into_iter().map(selectors::emit).collect::<Vec<_>>().join(", ");
        writeln!(out, "        {id} => const {{ &[{list}] }}, // {}", c.name).unwrap();
    }
    out.push_str("        _ => &[],\n    }\n}");
}

#[test]
#[should_panic(expected = "review ongoing effect on Test minion")]
fn conditional_power_needs_review_before_it_can_become_a_flat_bonus() {
    let card: Card = serde_json::from_value(serde_json::json!({
        "name": "Test minion", "type": "Minion", "keywords": {}, "script": {},
        "text": "Other nearby allies have +1 power during your turn."
    })).unwrap();
    instructions(&card);
}

fn collection_requirement(text:&str)->[u64;4] {
    match text.split_once("Genesis → You may cast a ").expect("collection instruction").0 {
        "" => [0;4],
        "(A)(A) — " => [2,0,0,0],
        "(E)(E) — " => [0,2,0,0],
        "(F)(F) — " => [0,0,2,0],
        "(W)(W) — " => [0,0,0,2],
        _ => panic!("review collection threshold"),
    }
}

// Preserve the historical review wire format only at the display boundary.
fn pip_label(pips:[u64;4], sparse:bool)->Value {
    ELEMENTS.into_iter().zip(pips).filter(|(_,n)|!sparse || *n!=0)
        .map(|(e,n)|(e.to_owned(),Value::from(n))).collect()
}
#[derive(Debug, Copy, Clone)]
struct CollectionGenesis {
    index: usize,
    choices: &'static [&'static str],
    thresholds: [u64; 4],
}

impl CollectionGenesis {
    fn bind(card: &Card) -> Option<Self> {
        if card.kind != "Site" { return None; }
        let mut hits = crate::declarations::COLLECTION_GENESIS.iter().enumerate()
            .filter(|(_, (text, _))| card.text == *text);
        let (index, &(printed, choices)) = hits.next()?;
        assert!(hits.next().is_none(), "duplicate Collection Genesis for {}", card.name);
        Some(Self { index, choices, thresholds: collection_requirement(printed) })
    }
}

fn collection_rules(cards: &[Card], slots: &[Slots], out: &mut String) {
    out.push_str("    pub(crate) fn collection_genesis(self) -> Option<(&'static [Self], crate::cards::Thresholds)> {\n");
    out.push_str("        use crate::cards::Thresholds;\n        Some(match self.0 {\n");
    let mut bound = slots.iter().enumerate().filter_map(|(id, slot)| slot.collection.map(|rule| (id, rule))).collect::<Vec<_>>();
    bound.sort_by_key(|(_, rule)| rule.index);
    for (source, CollectionGenesis { choices, thresholds, .. }) in bound {
        let site = &cards[source].name;
        let (_, effect) = cards[source].text.split_once("Genesis → You may cast a ")
            .unwrap_or_else(|| panic!("review Collection Genesis for {site}"));
        let subject = effect.strip_suffix(" from your collection to this site.")
            .unwrap_or_else(|| panic!("review Collection destination for {site}"));
        // Validate the complete group without deriving offer order from catalogue order.
        let eligible = cards.iter().filter(|card| {
            card.kind == "Minion" && !token(card) && (card.name == subject
                || (choices.len() > 1 && card.name.strip_suffix(subject).is_some_and(|prefix| prefix.ends_with(' '))))
        }).map(|card| card.name.as_str()).collect::<BTreeSet<_>>();
        assert!(!choices.is_empty() && eligible.len() == choices.len()
            && eligible == choices.iter().copied().collect(),
            "review {subject} choices for {site}");
        let ids = choices.iter().map(|name| format!("named::{}", name.replace(' ', ""))).collect::<Vec<_>>();
        writeln!(out, "            {source} => (const {{ &[{}] }}, {}), // {site}", ids.join(", "), format_affinity(thresholds)).unwrap();
    }
    out.push_str("            _ if matches!(self.collection_entry(),Some(CollectionEntry::CastAlphaBeastHere {..})) => (Self::ALPHA_BEASTS, Thresholds::default()),\n");
    out.push_str("            _ => return None,\n        })\n    }\n");
}

use super::declarations::{Instruction, RandomRule, INSTRUCTIONS, UNIT_ACTIVATED_RULES, UNIT_RULE_ABILITIES, IMMEDIATE_MAGIC_RULES};

#[path = "printed_rules.rs"]
mod printed_rules;
pub(crate) use printed_rules::PrintedRule;
use printed_rules::{PrintedRules, emit_printed, emit_rows, printed_bindings, printed_rows};

#[derive(Default, Debug)]
pub struct Slots {
    spell_restriction: Option<SpellRestriction>,
    collection: Option<CollectionGenesis>,
    simple_genesis: Option<PrintedRule<SimpleGenesis>>,
    paid_token: Option<PaidToken>,
    temporary_affinity: Option<[u64; 4]>,
    pub(crate) printed: PrintedRules,
    movement: Vec<PrintedRule<crate::declarations::MovementRuleSpec>>,
    site_aura_end: Option<PrintedRule<(crate::declarations::SiteAuraEndTiming, crate::declarations::SiteAuraEndEffect)>>,
    layers: Vec<(&'static str, layers::Rule)>,
    aura_duration: Option<u8>,
    artifact_activation: Option<ArtifactActivation>,
    transformation: Option<Transformation>,
    equipment: Option<(&'static str, equipment_rule::EquipmentRule)>,
    permanent: Option<(&'static str, permanent_rule::ops::PermanentRule)>,
    borrowing: Option<(&'static str, borrowing::ops::Borrow)>,
    bearer_movement: Option<(Box<str>, i8)>,
    damage_trap: Option<(&'static str, crate::declarations::DamageTrap)>,
    strikes: Vec<(&'static str, crate::declarations::StrikePolicy)>,
    terrain: Option<(&'static str, terrain_rule::TerrainRule)>,
    encounter: Option<(&'static str, encounter_rule::ops::EncounterRule)>,
    site_income: Option<(SiteIncome, &'static str)>,
    minion_rule: Option<(Box<str>, minion_rule::ops::MinionRule)>,
    minion_deathrite: Option<(Box<str>, crate::declarations::MinionDeathriteSpec)>,
    battle_rule: Option<(&'static str, battle_rule::ops::BattleRule)>,
    entry_constraint: Option<(&'static str, entry_constraint::ops::EntryConstraint)>,
    pub(crate) allocation: Option<allocations::Allocation>,
    redirect: Option<(&'static str, crate::declarations::Redirect, bool)>,
    damage_policies: Vec<(Box<str>, prevention::Policy)>,
    sources: Vec<(usize, Bound)>,
    preventions: Option<u8>,
    random: Option<RandomRule>,
    reveals: [Option<Reveal>; 2],
}

#[derive(Debug, PartialEq, Eq, Copy, Clone)]
enum SiteFilter { Beast, Evil }

#[derive(Debug, PartialEq, Eq)]
enum Bound {
    Aim(core_plans::ops::Aim),
    Magic(magic::Plan),
    Targeted(targeted::Plan, targeted::Part),
    Immediate(usize),
    UnitActivated(usize),
    UnitAbility(usize),
    ZonePlan(zone_plan::ops::ZonePlan),
    ShotTrigger(shot_trigger::ops::ShotTrigger),
    ShotRule(shot_rule::ops::ShotRule),
    ShotRecast,
    PromptedGenesis(prompted_genesis::ops::PromptedGenesis),
    TakeThenBottom(u8),
    Delayed(delayed::ops::SleepUntilHurt),
    Sequence(usize),
    Resolution(usize),
    Cast(&'static [CastRule]),
    NextCast(SiteFilter),
    MarkedCast(u8, u8),
    TapSite,
    Require(Adjacent),
    When(Condition, Keyword),
    Grant(Grant),
    Direct(Instruction),
    Reveal(usize),
    Copy(super::declarations::EntryCopySpec),
}

impl RandomRule {
    fn method(self) -> &'static str {
        match self {
            Self::AllByBearerController => "controls_all_random",
            Self::OpposingByUnitController => "controls_opponent_random",
        }
    }
}

impl Slots {
    fn bind(&mut self, kind: &str, instruction: Instruction) -> Result<(), &'static str> {
        use RandomRule::*;
        match (kind, instruction) {
            ("Minion", Instruction::Lives(n)) => {
                let count = u8::try_from(n).ok().and_then(|n| n.checked_sub(1)).ok_or("invalid lives")?;
                if self.preventions.is_some() { return Err("duplicate lives"); }
                self.preventions = Some(count);
            }
            ("Minion", Instruction::Determine(rule @ OpposingByUnitController))
            | ("Artifact", Instruction::Determine(rule @ AllByBearerController)) => {
                if self.random.is_some() { return Err("duplicate random control"); }
                self.random = Some(rule);
            }
            _ => return Err("wrong source kind"),
        }
        Ok(())
    }
}

// Resolve a reviewed source once. Both the emitter and the analysis consume
// this binding. Keep unrelated native rules out of the authoring vocabulary.
fn authored(card: &Card, line: &str) -> Option<Bound> {
    let mut bound = if card.kind == "Magic" {
        let mut zone = delayed::bind(line).map(Bound::Delayed);
        for (text, plan) in LOOK_RULES {
            if line == *text {
                let rule = Bound::TakeThenBottom(delayed::lower_look(plan));
                assert!(zone.replace(rule).is_none(), "ambiguous zone rule on {}", card.name);
            }
        }
        if zone.is_none() {
            for (text, _) in LOOK_RULES {
                let prefix = text.split_inclusive('.').next().expect("empty look selector");
                assert!(!line.starts_with(prefix), "review spell look on {}", card.name);
            }
        }
        zone
    } else {
        None
    };
    if bound.is_some() {
        assert_eq!(card.text, line, "review zone companion on {}", card.name);
    }
    if card.text == line && matches!(card.kind.as_str(), "Magic" | "Site") {
        for (id, rule) in SEQUENCES.iter().enumerate() {
            if card.kind == rule.kind() && line == rule.text {
                assert!(bound.replace(Bound::Sequence(id)).is_none(), "ambiguous declaration on {}", card.name);
            }
        }
    }
    bound
}

pub(crate) fn instructions(card: &Card) -> Slots {
    use crate::declarations as d;
    use crate::dsl::printed::unique_match;
    let mut slots = Slots {
        printed: PrintedRules::bind(card),
        spell_restriction: SpellRestriction::bind(card),
        collection: CollectionGenesis::bind(card),
        simple_genesis: unique_match("Site", &card.name,
            SITE_GENESIS_SIMPLE_RULES.iter().enumerate().filter_map(|(index, &(op, text))|
                (card.kind == "Site" && card.text == text).then_some((text, PrintedRule { index, text, op })))),
        paid_token: paid_token_rule(card),
        temporary_affinity: temp_genesis_affinity_rule(card),
        damage_trap: damage_trap(card),
        layers: layers::contributions(card).collect(),
        site_aura_end: {
            let mut hits = d::SITE_AURA_END_TRIGGERS.iter().enumerate().filter_map(|(index, &(kind, text, timing, effect))|
                (kind == card.kind && card.text == text).then_some(PrintedRule { index, text, op: (timing, effect) }));
            let rule = hits.next();
            assert!(hits.next().is_none(), "ambiguous site aura end trigger on {}", card.name);
            rule
        },
        aura_duration: aura_duration(card),
        artifact_activation: ArtifactActivation::bind(card),
        transformation: transformation(card),
        equipment: equipment_rule::bind(card),
        permanent: permanent_rule::bind(card),
        borrowing: borrowing::bind(card),
        bearer_movement: d::bearer_movement(card).map(|(line, n)| (line.into(), n)),
        strikes: d::strikes(card).collect(),
        terrain: terrain_rule::bind(card),
        encounter: encounter_rule::bind(card),
        site_income: unique_match("Site", &card.name, card.text.lines().filter(|_| card.kind == "Site")
            .flat_map(|line| SITE_INCOME_RULES.iter().filter_map(move |&(op, text)|
                (line == text).then_some((text, (op, text)))))),
        minion_rule: minion_rule::bind(card).map(|(line, op)| (line.into(), op)),
        minion_deathrite: d::minion_deathrite(card).map(|(line, op)| (line.into(), op)),
        battle_rule: battle_rule::bind(card),
        entry_constraint: entry_constraint::bind(card),
        allocation: allocations::bind(card),
        redirect: redirect_binding(card),
        ..Slots::default()
    };
    for (i, (_, strike)) in slots.strikes.iter().enumerate() {
        assert!(!slots.strikes[..i].iter().any(|(_, rule)| rule.method() == strike.method()),
            "duplicate {} on {}", strike.method(), card.name);
    }
    slots.bind_prevention(card);
    for (i, line) in card.text.lines().enumerate() {
        let mut source = match (card.kind.as_str(), line) {
            ("Site", _) => NEXT_CASTS.iter().find(|(text,_)| line == *text).map(|(_,f)| Bound::NextCast(*f)),
            ("Avatar", MARKED_CAST) => Some(Bound::MarkedCast(3, 1)),
            ("Avatar", "Tap → Play or draw a site.") if !card.text.contains("Treasure Maps") => Some(Bound::TapSite),
            _ => None,
        };
        for (index, &(kind, text, op)) in d::MOVEMENT_RULES.iter().enumerate() {
            if kind == card.kind && text == line {
                assert!(!slots.movement.iter().any(|r| r.op == op), "duplicate clause {op}");
                slots.movement.push(PrintedRule { index, text, op });
            }
        }
        if let Some(rule) = authored(card, line) {
            assert!(source.replace(rule).is_none(), "conflicting instruction on {}", card.name);
        }
        if card.kind == "Minion" {
            if let Some(grant) = grant(card, line) {
                assert!(source.replace(Bound::Grant(grant)).is_none(), "conflicting grant on {}", card.name);
            }
            if let Some(plan) = aim::bind(line) {
                assert!(source.replace(Bound::Aim(plan)).is_none(), "conflicting aim on {}", card.name);
                assert!(!slots.sources.iter().any(|(_, b)| matches!(b, Bound::Aim(_))),
                    "multiple aimed abilities on {} require distinct choices", card.name);
            }
            for (id, &(text, _)) in DEFINITIONS.iter().enumerate() {
                if line == text {
                    assert!(source.replace(Bound::Resolution(id)).is_none());
                }
            }
            for (text, rules) in MINION_CAST {
                if line == *text { assert!(source.replace(Bound::Cast(rules.as_slice())).is_none()); }
            }
            for &(text, rule) in ZERO_UNLESS_ADJACENT {
                if line == text {
                    assert!(!slots.sources.iter().any(|(_, b)| matches!(b, Bound::Require(_))),
                        "ambiguous adjacent power requirement on {}", card.name);
                    assert!(source.replace(Bound::Require(rule)).is_none());
                }
            }
            for &(text, condition, keyword) in CONDITIONAL_KEYWORDS {
                if line == text {
                    let binding = Bound::When(condition, keyword);
                    assert!(!slots.sources.iter().any(|(_, b)| *b == binding), "duplicate clause on {}", card.name);
                    assert!(source.replace(binding).is_none());
                }
            }
            for (index, (slot, (phase, prefix))) in slots.reveals.iter_mut().zip(REVEAL_PHASES).enumerate() {
                if let Some(body) = line.strip_prefix(prefix) {
                    assert!(slot.is_none(), "multiple {phase} reveals on {}: {line}", card.name);
                    assert!(source.replace(Bound::Reveal(index)).is_none(), "conflicting reveal on {}", card.name);
                    *slot = Some(reveal_top(body).unwrap_or_else(|| panic!("review {}: {line}", card.name)));
                }
            }
        }
        for &(kind, text, requirement) in super::declarations::ENTRY_COPY_RULES {
            if card.kind == kind && text == line {
                assert!(source.is_none() && !slots.sources.iter().any(|(_, b)| matches!(b, Bound::Copy(_))),
                    "duplicate copy source {} line {} {line}", card.name, i + 1);
                source = Some(Bound::Copy(requirement));
            }
        }
        for &(text, instruction) in INSTRUCTIONS {
            if line.starts_with(text) {
                assert_eq!(line, text, "unreviewed suffix on {} line {}", card.name, i + 1);
                assert!(source.is_none(), "multiple meanings for {} line {} {line}: {source:?}, {instruction:?}", card.name, i+1);
                source = Some(Bound::Direct(instruction));
                slots.bind(&card.kind, instruction).unwrap_or_else(|error| {
                    panic!("{} line {} {line:?} {instruction:?} conflicts with {slots:?}: {error}", card.name, i+1)
                });
            }
        }
        if let Some(binding) = source {
            assert!(!slots.sources.iter().any(|(_, other)| *other == binding && matches!(binding,
                Bound::NextCast(_) | Bound::MarkedCast(..) | Bound::TapSite)), "duplicate permission on {} line {}", card.name, i+1);
            slots.sources.push((i, binding));
        }
    }
    // Associate each policy with its exact printed line once, before either emitter runs.
    let mut attach = |text: &str, rule: Bound| {
        let mut matches = card.text.lines().enumerate().filter(|(_, line)| *line == text);
        let (i, _) = matches.next().unwrap_or_else(|| panic!("unbound rule on {}: {text}", card.name));
        assert!(matches.next().is_none(), "duplicate rule on {}: {text}", card.name);
        let Err(index) = slots.sources.binary_search_by_key(&i, |(line, _)| *line) else {
            panic!("conflicting rule on {}: {text}", card.name);
        };
        slots.sources.insert(index, (i, rule));
    };
    if let Some((text, index)) = activation(card, UNIT_ACTIVATED_RULES) {
        attach(text, Bound::UnitActivated(index));
    }
    if let Some((text, index)) = activation(card, UNIT_RULE_ABILITIES) {
        attach(text, Bound::UnitAbility(index));
    }
    if let Some(plan) = targeted::bind(card) {
        if let Some((permission, effect)) = card.text.split_once("\n\n") {
            attach(permission, Bound::Targeted(plan, targeted::Part::Permission));
            attach(effect, Bound::Targeted(plan, targeted::Part::Effect));
        } else {
            attach(&card.text, Bound::Targeted(plan, targeted::Part::Cast));
        }
    }
    if let Some(plan) = magic::bind(card) {
        attach(&card.text, Bound::Magic(plan));
    }
    if let Some(index) = crate::routes::immediate(card) {
        attach(&card.text, Bound::Immediate(index));
    }
    if let Some((text, plan)) = zone_plan::bind(card) {
        attach(text, Bound::ZonePlan(plan));
    }
    if let Some((text, rule)) = prompted_genesis::bind(card) {
        attach(text, Bound::PromptedGenesis(rule));
    }
    if let Some((text, trigger)) = shot_trigger::bind(card) {
        // A leading keyword has its own occurrence.
        attach(text.rsplit("\n\n").next().unwrap(), Bound::ShotTrigger(trigger));
    }
    if let Some((text, rule)) = shot_rule::bind(card) {
        if rule.cemetery() {
            let (shot, permission) = text.split_once("\n\n").expect("missing recast permission");
            attach(shot, Bound::ShotRule(rule));
            attach(permission, Bound::ShotRecast);
        } else {
            attach(text, Bound::ShotRule(rule));
        }
    }
    slots
}

// Each activation column can encode a single ability per printing.
fn activation<T>(card: &Card, rules: &[(&str, &'static str, T)]) -> Option<(&'static str, usize)> {
    let mut matches = rules.iter().enumerate().filter(|(_, (kind, printed, _))| {
        card.kind == *kind && card.text.lines().any(|line| line == *printed)
    });
    let (index, (_, text, _)) = matches.next()?;
    assert!(matches.next().is_none(), "ambiguous activation on {}", card.name);
    Some((text, index))
}

#[test]
#[should_panic(expected = "ambiguous activation")]
fn different_unit_activations_cannot_shadow_one_another() {
    let mut card = crate::catalogue().into_iter().find(|c| c.name == "Abaddon Succubus").unwrap();
    card.text.push_str("\n\n");
    card.text.push_str(crate::dsl::book::BookBurners::TEXT);
    instructions(&card);
}

#[test]
fn conflicting_or_repeated_site_income_cannot_shadow_another_clause() {
    use crate::dsl::book::{Avalon, CaerleonUponUsk};
    let mut card = crate::catalogue().into_iter().find(|c| c.name == Avalon::NAME).unwrap();
    assert!(matches!(instructions(&card).site_income, Some((SiteIncome::Shared, _))));
    for second in [CaerleonUponUsk::TEXT, Avalon::TEXT] {
        card.text = format!("{}\n\n{second}", Avalon::TEXT);
        let error = std::panic::catch_unwind(|| instructions(&card)).err().expect("ambiguous income");
        let message = error.downcast_ref::<String>().unwrap();
        assert!(message.contains("ambiguous") && message.contains(Avalon::NAME) && message.contains(second));
    }
}

// The grammar can resolve these rules without looking up a printing or a
// registered operand. Check the actual typed source, including bound companions.
pub(crate) fn text_rule(card: &Card, slots: &Slots, owner: &str, key: &str, clause: &str) -> bool {
    use crate::declarations::{Cast, DrawHook, MinionDeathriteSpec};
    match owner {
        "CARD_IR" => {
            let hook = match key.split_once('/').map(|(hook, _)| hook) {
                Some("Genesis") => DrawHook::Genesis,
                Some("Deathrite") => DrawHook::Deathrite,
                Some("EndOfTurn") => return card.text.lines().any(|line| line.trim() == clause)
                    && crate::effects::end_step_program(&card.kind, &card.name, clause).is_some(),
                _ => return false,
            };
            // The ledger can cite both the full trigger and its effect.
            crate::effects::grammar_draw(card, hook).is_some_and(|(line, _)| {
                line == clause || line.split_once(" → ").is_some_and(|(_, effect)| effect == clause)
            })
        },
        "CAST_PROGRAMS" => matches!(
            crate::effects::reviewed_cast(card),
            Some(Cast::Aboveground(_))
        ),
        "minion_rule" => matches!(
            slots.minion_rule,
            Some((_, minion_rule::ops::MinionRule::LeaveToken { .. }))
        ),
        "minion_deathrite" => matches!(slots.minion_deathrite, Some((_, MinionDeathriteSpec::RevealAndSummon { .. }))),
        "site_transform" => slots.transformation.is_some(),
        "relic_discount" => slots.relic_discount(&card.text).is_some(),
        "generated_cards" => {
            keywords(card) & (Keywords::CARRIES_ALLIED_MINIONS | Keywords::CARRIES_ONE_ALLY) != 0
        }
        _ => slots.sources.iter().any(|(_, rule)| match (owner, rule) {
            ("avatar_site_action", Bound::TapSite)
            | ("marked_cast_policy", Bound::MarkedCast(..)) => true,
            ("start_reveal", Bound::Reveal(0)) | ("end_reveal", Bound::Reveal(1)) => true,
            (
                "minion_grants+allies_wrap_vertical",
                Bound::Grant(grant),
            ) => selectors::selector(*grant).area == sorcery_engine::ongoing::Area::OuterRowSites,
            _ => false,
        }),
    }
}
fn bind_magic<T>(card: &Card, plans: impl Iterator<Item = (&'static str, T)>) -> Option<T> {
    if card.kind != "Magic" {
        return None;
    }
    crate::dsl::printed::unique_match("Magic", &card.name, plans.filter(|(text, _)| card.text == *text))
}

#[cfg(test)]
fn check_magic_emission(
    card: &Card, rule: impl std::fmt::Debug, emit: fn(&mut String, &[Card], &[Slots]),
) -> (String, Vec<Slots>) {
    let cards = std::slice::from_ref(card);
    let slots = bind_cards(cards);
    let mut generated = String::new();
    emit(&mut generated, cards, &slots);
    assert!(generated.contains(&format!("{rule:?}")), "missing {rule:?} for {}", card.text);
    (generated, slots)
}

pub fn bind_cards(cards: &[Card]) -> Vec<Slots> {
    cards.iter().map(instructions).collect()
}

// A split or repeated occurrence needs an explicit list of keys in printed order.
// Matching is local to one card. Ledger order is never an execution priority.
fn occurrence_rows(
    name: &str, line: &str, number: usize, rows: &[Clause<'_>], keys: &[&str],
    seen: &mut BTreeSet<String>,
) -> Vec<usize> {
    let key = |i: usize| format!("{}/{}", rows[i].hook, rows[i].ordinal);
    let indices: Vec<_> = if keys.is_empty() {
        let hits: Vec<_> = (0..rows.len()).filter(|&i| rows[i].clause == line).collect();
        assert_eq!(hits.len(), 1, "{name} line {number} needs an explicit mapping: {line} {:?}", hits.iter().copied().map(key).collect::<Vec<_>>());
        hits
    } else {
        keys.iter().map(|&k| {
            (0..rows.len()).find(|&i| key(i) == k)
                .unwrap_or_else(|| panic!("missing {name} {k} on line {number}"))
        }).collect()
    };
    let printed = indices.iter().map(|&i| {
        let cell = rows[i].clause;
        cell.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
            .map_or_else(|| cell.to_owned(), |s| s.replace("\"\"", "\""))
    }).collect::<Vec<_>>().join(" ");
    assert_eq!(printed, line, "incomplete mapping on {name} line {number}");
    for &i in &indices {
        assert!(seen.insert(key(i)), "reused {name} {} on line {number}", key(i));
    }
    indices
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Checkpoint {
    Genesis, Activated, Start, End, Death, AllyDeath, AfterMagic, AllyAttacked,
}
const CHECKPOINTS: &[(Checkpoint, &str)] = &[
    (Checkpoint::Genesis, "genesis"), (Checkpoint::Activated, "activated"),
    (Checkpoint::Start, "start"), (Checkpoint::End, "end"),
    (Checkpoint::Death, "death"), (Checkpoint::AllyDeath, "ally_death"),
    (Checkpoint::AfterMagic, "after_magic"), (Checkpoint::AllyAttacked, "ally_attacked"),
];

impl Program {
    // Runtime tables and explanation groups use the same dispatch points.
    fn checkpoints(self) -> &'static [Checkpoint] {
        use super::declarations::resolutions::ops::Timing;
        use Checkpoint::*;
        match self {
            Program::OnTurn(Timing::Start, _) => &[Start],
            Program::OnTurn(Timing::End, _) => &[End],
            Program::OnTurn(Timing::StartAndEnd, _) => &[Start, End],
            Program::TapToFind(_) => &[Activated],
            Program::DeployAdjacent { also_on_death: true, .. } => &[Genesis, Death],
            Program::ReturnAtStart { .. } | Program::FromCollectionOnDeath { .. } => &[Death],
            Program::RiseOnAllyDeath { .. } => &[AllyDeath],
            Program::MayPushHereAfterMagic { .. } => &[AfterMagic],
            Program::MayReturnAttackedAllyHere { .. } => &[AllyAttacked],
            _ => &[Genesis],
        }
    }
}

impl Slots {
    fn programs(&self) -> [Option<usize>; CHECKPOINTS.len()] {
        let mut slots = [None; CHECKPOINTS.len()];
        for (_, bound) in &self.sources {
            let Bound::Resolution(id) = bound else { continue };
            for &event in DEFINITIONS[*id].1.checkpoints() {
                assert!(slots[event as usize].replace(*id).is_none(), "overlapping resolution checkpoint");
            }
        }
        slots
    }
    pub(super) fn genesis_resolution(&self) -> Option<&'static str> {
        match DEFINITIONS[self.programs()[Checkpoint::Genesis as usize]?].1 {
            Program::TapToFind(_) | Program::OnTurn(..) => None,
            Program::Meet(_) | Program::ForwardStrike { .. } => Some("catalog::minion_flights::travel_genesis"),
            Program::DeployAdjacent { .. } => Some("catalog::minion_drags::deploy_adjacent"),
            Program::Find(_) => Some("catalog::genesis_zones::search_genesis"),
            _ => Some("catalog::minion_turn_choices::resolve_genesis"),
        }
    }

    fn find_source<T>(&self, select: impl Fn(&Bound) -> Option<T>) -> Option<T> {
        self.sources.iter().find_map(|(_, bound)| select(bound))
    }

    pub(crate) fn magic(&self) -> Option<magic::Plan> {
        self.find_source(|rule| match rule {
            Bound::Magic(plan) => Some(*plan),
            _ => None,
        })
    }

    pub(crate) fn targeted(&self) -> Option<targeted::Plan> {
        self.find_source(|rule| match rule {
            Bound::Targeted(plan, targeted::Part::Cast | targeted::Part::Effect) => Some(*plan),
            _ => None,
        })
    }

    pub(crate) fn immediate(&self) -> Option<usize> {
        self.find_source(|rule| match rule {
            Bound::Immediate(id) => Some(*id),
            _ => None,
        })
    }

    pub(super) fn chooses_on_resolution(&self) -> bool {
        self.sources.iter().any(|(_, b)| matches!(b, Bound::Delayed(_)))
    }

    pub(super) fn zone_handler(&self) -> Option<String> {
        self.find_source(|b| match b {
            Bound::TakeThenBottom(n) => Some(format!("take_then_bottom::<TRACE, R, {n}>")),
            Bound::Delayed(_) => Some("run_delayed::<TRACE, R>".into()),
            _ => None,
        })
    }
}

#[test]
fn smaller_look_changes_the_bound_handler() {
    use crate::dsl::vocabulary::*;
    let declaration = spell().look(YourSpellbook, 3).take_one_into(YourHand).bottom_rest_in_any_order();
    let slot = Slots { sources: vec![(0, Bound::TakeThenBottom(delayed::lower_look(&declaration)))], ..Slots::default() };
    assert_eq!(slot.zone_handler().unwrap(), "take_then_bottom::<TRACE, R, 3>");
}


/// Bind one validated clause, keeping numeric characteristics separate from
/// the whole printing. Several clauses can share a card's keyword word.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Printed { Flag(u32), Range(u8), Movement(u8) }

fn printed_attributes(card: &Card, text: &str) -> Option<Vec<Printed>> {
    use Printed::*;
    let bits = keywords(card);
    let mut attrs = vec![];
    for part in text.split(", ") {
        let attr = match part.trim() {
            "Can't defend." | "Can't defend" => Flag(Keywords::CANNOT_DEFEND),
            "Can't defend or intercept." if bits & Keywords::CANNOT_INTERCEPT != 0 => {
                attrs.push(Flag(Keywords::CANNOT_INTERCEPT));
                Flag(Keywords::CANNOT_DEFEND)
            }
            "Can't move to defend." => Flag(Keywords::CANNOT_MOVE_TO_DEFEND),
            "Units attacked by Harrassing Ruffians can't be defended." => Flag(Keywords::CANNOT_BE_DEFENDED),
            "Airborne" => Flag(Keywords::AIRBORNE),
            "Burrowing" => Flag(Keywords::BURROWING),
            "Submerge" => Flag(Keywords::SUBMERGE),
            "Voidwalk" => Flag(Keywords::VOIDWALK),
            "Charge" => Flag(Keywords::CHARGE),
            "Immobile" => Flag(Keywords::IMMOBILE),
            "Lethal" => Flag(Keywords::LETHAL),
            "Stealth" => Flag(Keywords::STEALTH),
            "Ward" => Flag(Keywords::WARD),
            "Lance" => Flag(Keywords::LANCE),
            "Spellcaster" => Flag(Keywords::SPELLCASTER),
            "Waterbound" => Flag(Keywords::WATERBOUND),
            "Landbound" => Flag(Keywords::LANDBOUND),
            "Air Spellcaster" if card.keywords["spellcasterElement"] == "air" => Flag(Keywords::SPELLCASTER),
            "Fire Spellcaster" if card.elements.iter().any(|e| e.eq_ignore_ascii_case("fire")) => {
                Flag(Keywords::SPELLCASTER)
            }
            "Can't be targeted or damaged by magic." => Flag(Keywords::MAGIC_PROTECTED),
            "Can't drop artifacts." if card.kind == "Minion" => Flag(Keywords::UNIT_CANT_DROP),
            "Movement +1" => Movement(1),
            "Movement +2" => Movement(2),
            "Movement +3" => Movement(3),
            "Ranged" => Range(card.keywords["ranged"].as_u64()?.try_into().ok()?),
            "Ranged 2" => Range(2),
            "Ranged 3" => Range(3),
            _ => return None,
        };
        let valid = match attr {
            Flag(mask) => bits & mask != 0,
            Movement(n) => card.keywords["movement"].as_u64() == Some(n.into()),
            Range(n) => n > 0 && card.keywords["ranged"].as_u64() == Some(n.into()),
        };
        if !valid {
            return None;
        }
        attrs.push(attr);
    }
    Some(attrs)
}
fn printed_keyword_projection(card:&Card,text:&str)->Option<(String,&'static str)>{
    printed_attributes(card,text)?;
    Some((format!("printed: {}",text.split(", ").map(str::trim).collect::<Vec<_>>().join(", ")),"generated_cards"))
}

// Index in the generated CardIr hook array. StartTrigger is a ledger alias.
fn hook_slot(hook: &str) -> Option<(usize, &'static str)> {
    Some(match hook {
        "Cast" => (0, "Cast"),
        "Genesis" => (1, "Genesis"),
        "Deathrite" => (2, "Deathrite"),
        "StartOfTurn" | "StartTrigger" => (3, "StartOfTurn"),
        "EndOfTurn" => (4, "EndOfTurn"),
        _ => return None,
    })
}

fn program_projection(
    ev: &crate::effects::ProgramEvidence,
    hook: &str,
    ordinal: &str,
) -> Option<(String, &'static str)> {
    if hook == "Cast"
        && let Some(cp) = &ev.cast_program
    {
        return Some((format!("{cp} target={}", ev.domain), "CAST_PROGRAMS"));
    }
    let idx = match hook {
        "Static" => {
            let mut parts = Vec::new();
            if ev.static_extra_mana != 0 {
                parts.push(format!("static_extra_mana={}", ev.static_extra_mana));
            }
            if ev.aura_extra_mana != 0 {
                parts.push(format!("aura_extra_mana={}", ev.aura_extra_mana));
            }
            if ev.static_power != 0 {
                parts.push(format!("static_power={}", ev.static_power));
            }
            return (!parts.is_empty()).then(|| (parts.join(", "), "CARD_IR"));
        }
        _ => hook_slot(hook)?.0,
    };
    let ops = &ev.hooks[idx];
    if ops.is_empty() {
        return None;
    }
    let ord = ordinal.parse::<usize>().unwrap_or(0);
    let summary = if ops.len() == 1 {
        ops[0].clone()
    } else if ord < ops.len() {
        ops[ord].clone()
    } else {
        ops.join(", ")
    };
    Some((summary, "CARD_IR"))
}

// Use the canonical declaration itself as the template. Only the duration
// may vary when a synthetic printing reuses a timed aura.
fn timed_aura(text: &str) -> Option<(&str, u8, &str)> {
    let (before, rest) = text.split_once("Lasts ")?;
    if !before.is_empty() && !before.ends_with(char::is_whitespace) { return None; }
    let (amount, after) = rest.split_once(" of your turns.")?;
    if after.contains("Lasts ") { return None; }
    Some((before, super::declarations::positive_amount(amount)?, after))
}

pub(crate) fn aura_duration(card: &Card) -> Option<u8> {
    if card.kind != "Aura" { return None; }
    timed_aura(&card.text).map(|(_, turns, _)| turns)
}

pub(crate) fn aura_matches(card: &Card, pattern: &str) -> bool {
    if card.kind != "Aura" { return false; }
    match timed_aura(pattern) {
        None => card.text == pattern,
        Some((prefix, _, suffix)) => timed_aura(&card.text)
            .is_some_and(|(before, _, after)| before == prefix && after == suffix),
    }
}

const SEASONAL_RIVER_CLAUSE: &str = SEASONAL_RIVER_CLAUSES[0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SiteIncome { BackRow, AdjacentVoid, Shared, SharedWithWater, UniqueEnemyDead }

#[derive(Clone, Copy)]
enum SiteEndOfTurn {
    OccupiedLifeLoss(i16),
    SubmergeByTotalPower(i16),
}

const ALTERNATE_MINION_COST: i16 = 5;

impl PrintedRules {
    fn named_at(&self, card: &Card, key: &str, clause: &str) -> Option<crate::dsl::printed::NamedPermission> {
        use crate::dsl::printed::NamedPermission::*;
        let op = self.named_permission?.op;
        let keys: &[_] = match op {
            ProtectOwnSite => &["Static/1"],
            ImmutableSite | AlternateMinionCost | FireSpellcasterSite => &["Static/0"],
        };
        matches_clause(card, &Explicit(keys), key, clause).then_some(op)
    }

    fn site_end_of_turn(&self, card: &Card, key: &str, clause: &str) -> Option<SiteEndOfTurn> {
        use crate::dsl::printed::PrintedRule::*;
        let policy = match self.permission?.op {
            EvilOccupancyLifeLoss => SiteEndOfTurn::OccupiedLifeLoss(1),
            SubmergeAtTurnEnd => SiteEndOfTurn::SubmergeByTotalPower(5),
            EruptAtTurnStart => return None,
        };
        matches_clause(card, &Explicit(&["EndOfTurn/0"]), key, clause).then_some(policy)
    }

    fn eruption(&self, card: &Card, key: &str, clause: &str) -> Option<[i16; 3]> {
        use crate::dsl::printed::PrintedRule::EruptAtTurnStart;
        (self.permission?.op == EruptAtTurnStart && matches_clause(card, &Explicit(&["StartOfTurn/0"]), key, clause))
            .then_some([5, 3, 1])
    }
}

fn is_shared_mechanic(method: &str, value: &str) -> bool {
    if matches!(value, "AtlanteanFate" | "MidsummerFaerieMortal") {
        return false;
    }
    matches!(
        method,
        "site_income"
            | "is_seasonal_river"
            | "aura_summon_rule"
            | "aura_field_rule"
            | "movement_rules"
            | "deck_look_rule"
            | "death_life_rule"
            | "extends_surface_range"
            | "steps_after_ranged_strike"
            | "equipment_ranged_range"
            | "unit_transport"
            | "unit_transport_ongoing"
            | "attack_trigger"
            | "site_static_rule"
            | "site_activation"
            | "site_modifier"
            | "site_modifier_genesis"
            | "site_trigger"
            | "site_placement"
            | "artifact_activation"
            | "site_trigger_genesis"
            | "artifact_ability"
            | "minion_passive"
            | "minion_condition"
            | "minion_deathrite"
            | "site_board_rule"
            | "egg_rule"
            | "site_genesis_rule"
            | "unit_genesis"
            | "unit_rule_deathrite"
            | "hook_deathrite"
            | "hook_end_of_turn"
            | "combat_rule"
            | "permanent_static_rule"
            | "site_aura_static_rule"
            | "sentinel_trap_damage"
            | "minion_entry_rule"
            | "minion_trigger_rule"
            | "unit_projectile_rule"
            | "turn_choice_rule"
            | "genesis_zone_rule"
            | "search_rule"
            | "end_turn_policy"
            | "start_turn_policy"
            | "carried_by_beast"
            | "kill_trigger_policy"
            | "relic_discount"
            | "affinity_bonus"
            | "strike_damage_heals"
            | "required_cast_region"
            | "casts_minion_from_cemetery"
            | "printed_keywords"
            | "aura_duration"
            | "aura_behavior"
            | "omphalos_elements"
            | "casts_top_dragon_discount"
            | "recasts_banished_dead_minion"
            | "alternate_minion_cost"
            | "wall_rule"
            | "trap_damage"
            | "site_end_of_turn"
            | "start_destroy_aura"
            | "water_aura_rule"
            | "single_site_placement"
    )
}

fn explicit_split_clause(printed: &str, clause: &str) -> bool {
    const SPLITS: &[(&str, &[&str])] = &[
        (
            "(A) — Provides (2) instead but is destroyed when damaged.",
            &["(A) — Provides (2) instead", "but is destroyed when damaged."],
        ),
        (
            "(E) — Provides (2) instead but enemies can redirect damage dealt to this site to any unit.",
            &["(E) — Provides (2) instead", "but enemies can redirect damage dealt to this site to any unit."],
        ),
        (
            "(F) — Provides (2) instead but your opponent can cast minions to this site Stealthed.",
            &["(F) — Provides (2) instead", "but your opponent can cast minions to this site Stealthed."],
        ),
        (
            "Provides no mana, but if Arthur and Guinevere start your turn here, you win.",
            &["Provides no mana"],
        ),
        (
            "Flooded. Treat your opponent's cemetery as yours, and vice versa.",
            &["Flooded.", "Treat your opponent's cemetery as yours, and vice versa."],
        ),
        (
            "Genesis → You're on Death's Door until your next turn. Summon a dead minion here.",
            &["Genesis → You're on Death's Door until your next turn.", "Summon a dead minion here."],
        ),
        (
            "Banish this coin → Gain (1), or banish up to three cards from any cemetery.",
            &["Banish this coin → Gain (1)", "or banish up to three cards from any cemetery."],
        ),
    ];
    SPLITS.iter().any(|&(full, parts)| full == printed && parts.contains(&clause))
}

#[cfg(test)]
fn assert_printed_bindings<T: Copy + std::fmt::Debug + PartialEq>(
    rules: &[(&str, &str, T)],
    bind: fn(&Card) -> Option<(&str, T)>,
) {
    for &(kind, text, op) in rules {
        let mut card = crate::fixture_card("Renamed", kind, text);
        assert_eq!(bind(&card), Some((text, op)), "{kind}: {text}");
        card.kind.clear();
        assert!(bind(&card).is_none(), "bound wrong card kind: {text}");
    }
}

macro_rules! bind_policy {
    ($card:ident, $rules:path, $ty:ty) => {{
        static INDEX: std::sync::LazyLock<crate::dsl::printed::InstructionIndex<$ty>> =
            std::sync::LazyLock::new(|| crate::dsl::printed::InstructionIndex::new($rules));
        INDEX.bind(&$card.kind, &$card.text, &$card.name)
    }};
}
use bind_policy;

// Families with one (instruction, operation) slot share the same lookup,
// generated method and rename contract. Compound policies supply their own emitters.
macro_rules! slot_policy {
    ($ty:ident, $method:ident, $field:ident) => {
        pub(crate) fn bind(c: &Card) -> Option<(&'static str, $ty)> {
            super::bind_policy!(c, RULES, $ty)
        }

        pub(super) fn emit(out: &mut String, cards: &[Card], slots: &[super::Slots]) {
            out.push_str(include_str!(concat!(stringify!($method), "_ops.rs")));
            super::emit_bound_policy(out, cards, stringify!($method), stringify!($ty),
                slots.iter().map(|s| s.$field.map(|(_, op)| op)));
            out.push('\n');
        }

        #[test]
        fn printed_rules_survive_a_rename_and_reject_the_wrong_kind() {
            super::assert_printed_bindings(RULES, bind);
        }
    };
}
use slot_policy;

/// Only the generated static lookup is linked into the engine.
fn emit_bound_policy<T: std::fmt::Debug>(
    out: &mut String,
    cards: &[Card],
    method: &str,
    ty: &str,
    rules: impl ExactSizeIterator<Item = Option<T>>,
) {
    assert_eq!(cards.len(), rules.len());
    writeln!(out, "impl crate::cards::CardId {{ pub(crate) fn {method}(self)->Option<{ty}> {{ match self.0 {{").unwrap();
    for (id, (card, op)) in cards.iter().zip(rules).enumerate() {
        if let Some(op) = op {
            writeln!(out, "    {id} => Some({ty}::{op:?}), // {}", card.name).unwrap();
        }
    }
    out.push_str("_ => None,\n} } }");
}

#[derive(Debug)]
enum ArtifactActivation {
    Declared(&'static str, &'static str, crate::declarations::ArtifactActivationSpec),
    Discount { printed: Box<str>, element: Box<str>, amount: u16 },
    BearerShot,
}

impl ArtifactActivation {
    fn bind(card: &Card) -> Option<Self> {
        if card.kind != "Artifact" { return None; }
        let mut rules = card.text.lines().flat_map(|line| {
            crate::declarations::ARTIFACT_ACTIVATIONS.iter()
                .filter_map(move |&(name, text, rule)| (text == line).then_some(Self::Declared(name, text, rule)))
                .chain(relic_discount(card, line))
        }).chain(core_plans::bearer_shot(card).then_some(Self::BearerShot));
        let rule = rules.next()?;
        assert!(rules.next().is_none(), "review multiple activations on {}", card.name);
        Some(rule)
    }

    fn emit(&self) -> String {
        match self {
            Self::Declared(_, _, op) => op.emit(),
            Self::BearerShot => "Ability::DragShot".into(),
            Self::Discount { element, amount, .. } => {
                let mask = match element.as_ref() {
                    "elemental" => "Elements::AIR | Elements::EARTH | Elements::FIRE | Elements::WATER".into(),
                    _ => format!("Elements::{}", element.to_ascii_uppercase()),
                };
                format!("Ability::Relic(Relic::Discount {{ elements: {mask}, amount: {amount} }})")
            }
        }
    }
}

impl Slots {
    fn relic_discount(&self, clause: &str) -> Option<(&str, u16)> {
        let ArtifactActivation::Discount { printed, element, amount } = self.artifact_activation.as_ref()? else { return None };
        (printed.as_ref() == clause).then_some((element, *amount))
    }
}

fn relic_discount(card: &Card, line: &str) -> Option<ArtifactActivation> {
    let (cost, body) = line.split_once(" → This turn, bearer's next ")?;
    let (element, amount) = body.split_once(" spell requires no threshold and costs ")?;
    let amount = amount.strip_suffix(" less to cast.").expect("review bearer discount duration");
    assert!(cost.strip_prefix("Sacrifice ").is_some_and(|name| card.name.starts_with(name)), "review sacrifice on {}", card.name);
    assert!(matches!(element, "Air" | "Earth" | "Fire" | "Water" | "elemental"),
        "review discount element on {}", card.name);
    let discount: u16 = match amount {
        "③" => 3,
        _ => amount.strip_prefix('(').and_then(|n| n.strip_suffix(')'))
            .and_then(|n| n.parse().ok()).expect("review bearer discount amount"),
    };
    Some(ArtifactActivation::Discount { printed: line.into(), element: element.into(), amount: discount })
}

// Ledger joins printed paragraphs and escapes quoted TSV fields.
fn covers(instruction: &str, cell: &str) -> bool {
    let decoded;
    let text = if let Some(inner) = cell.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        decoded = inner.replace("\"\"", "\"");
        decoded.as_str()
    } else { cell };
    instruction.split_whitespace().eq(text.split_whitespace())
        || instruction.split("\n\n").any(|part| part == text)
}

fn declared_rule_projection(card: &Card, slots: &Slots, key: &str, text: &str) -> Option<(String, &'static str, &'static str, &'static str)> {
    if let Some((instruction,rule)) = &slots.minion_rule && covers(instruction,text) {
        return Some((format!("{rule:?}"), "minion_rule", "authored parameter", "typed"));
    }
    if let Some((instruction,rule)) = slots.entry_constraint && instruction.split(", ").last()==Some(text) {
        return Some((format!("{rule:?}"), "entry_constraint", "authored parameter", "typed"));
    }
    if let Some(PrintedRule { text: printed, op: (timing, effect), .. }) = slots.site_aura_end
        && covers(printed.rsplit("\n\n").next()?,text) {
            return Some((format!("{timing} → {effect}"),"site_aura_end_trigger","authored program","typed"));
        }
    if let Some(PrintedRule { text: printed, op: placement, .. }) = slots.printed.site_placement
        && (covers(printed.split("\n\n").next()?,text) && (text.starts_with("Conjure atop") || placement == crate::dsl::printed::SingleSitePlacement::NearbySite)
            || text == "Conjure to a single site." && printed.starts_with("Conjure to a single site. "))
        {
            return Some((placement.to_string(),"single_site_placement","authored parameter","typed"));
        }
    if let Some((instruction,rule)) = slots.terrain && covers(instruction,text) {
        return Some((format!("{rule:?}"), "terrain_rule", "authored parameter", "typed"));
    }
    if let Some(rule) = slots.printed.aura && rule.op == crate::declarations::AuraBehaviorSpec::CombatShield
        && rule.text == card.text && (rule.text.lines().next() == Some(text)
            || rule.text.split_once(". ").is_some_and(|(first, _)| text == format!("{first}."))) {
        return Some((rule.op.to_string(), "aura_behavior", "authored parameter", "typed"));
    }
    if let Some((instruction,rule)) = slots.battle_rule && (covers(instruction,text) || instruction.split_once(". ").is_some_and(|(first,rest)|text==format!("{first}.")||(text==rest && first.starts_with("May be cast"))||first.strip_prefix("Airborne, ").is_some_and(|body|Some(body)==text.strip_suffix('.')))) {
        return Some((format!("{rule:?}"), "battle_rule", "authored parameter", "typed"));
    }
    if let Some((instruction,rule)) = slots.permanent && (covers(instruction,text) || instruction.split_once(". ").is_some_and(|(first,rest)|text==format!("{first}.")||text==rest)) {
        return Some((format!("{rule:?}"), "permanent_rule", "authored parameter", "typed"));
    }
    if let Some((instruction,rule)) = slots.equipment && covers(instruction,text) && !text.starts_with("At the end of each player") {
        return Some((format!("{rule:?}"), "equipment_rule", "authored parameter", "typed"));
    }
    if let Some((instruction,rule)) = slots.encounter && (covers(instruction,text) || instruction.lines().any(|line| {
        let line=line.strip_prefix("Lance. ").unwrap_or(line);
        line==text || line.split_once(". ").is_some_and(|(first,rest)|text==format!("{first}.")||text==rest)
    })) {
        return Some((format!("{rule:?}"), "encounter_rule", "authored parameter", "typed"));
    }
    if let Some(plan) = slots.allocation && card.text.contains(text) {
        return Some((plan.description(), "allocation", "authored program", "typed"));
    }
    if let Some(meaning) = borrowing::projection(slots, text) {
        return Some((meaning, "borrowing", "authored program", "typed"));
    }
    if let Some((meaning, method)) = layers::projection(slots, text) {
        return Some((meaning, method, "authored parameter", "typed"));
    }
    if let Some((_, policy)) = slots.damage_policies.iter().find(|(printed, _)| printed.as_ref() == text.trim_end_matches('.')) {
        return Some((format!("{policy:?}"), policy.method(), "authored parameter", "typed"));
    }
    let classify = |meaning: String, method: &'static str, value: &str| {
        if is_shared_mechanic(method, value) {
            (meaning, method, "shared rule", "typed")
        } else {
            (meaning, method, "card dispatch", "dispatch")
        }
    };
    let trimmed = text.trim();
    if let Some((clause,rule,draw))=slots.redirect
        && (trimmed==clause || draw && trimmed==REDIRECT_DRAW) {
        return Some((format!("{rule:?} draw_on_death={draw}"), "printed_redirection","authored parameter","typed"));
    }
    if trimmed==card.text && let Some(op)=slots.transformation {
        return Some((format!("{op:?}"), "site_transform", "authored parameter","typed"));
    }
    if trimmed==card.text && let Some(op)=crate::effects::genesis_draw(card) {
        return Some((format!("DrawCounted({op:?})"),"genesis_draw","authored program","typed"));
    }
    if let Some((target, op)) = slots.printed.depth_cast.map(|r| r.op) && trimmed == card.text {
        return Some((format!("{target:?} => {op:?}"), "depth_cast", "authored program", "typed"));
    }
    if card.kind == "Minion" && trimmed == "Can't be moved by force." && card.clause(trimmed)
        && keywords(card) & (1 << 23) != 0 {
        return Some(("Keywords::IMMUNE_TO_FORCED_MOVEMENT".into(), "printed_keywords", "printed attribute", "typed"));
    }

    if card.kind == "Site" {
        if let Some((condition, clause)) = slots.site_income && trimmed == clause {
            return Some(classify(format!("SiteIncome::{condition:?}"), "site_income", &format!("{condition:?}")));
        }
        if trimmed == SEASONAL_RIVER_CLAUSE && card.clause(SEASONAL_RIVER_CLAUSE) {
            return Some(classify("is_seasonal_river=true".into(), "is_seasonal_river", "true"));
        }
    }
    for (method, rule) in [("aura_summon_rule", slots.printed.aura_summon), ("aura_field_rule", slots.printed.aura_field)] {
        if let Some(rule) = rule && trimmed == rule.text {
            return Some(classify(format!("AuraFieldRule::{}", rule.op), method, &rule.op.to_string()));
        }
    }
    if let Some(rule) = slots.movement.iter().find(|r| r.text == trimmed) {
        return Some(classify(format!("MovementRule::{}", rule.op), "movement_rules", "typed"));
    }
    if card.kind == "Site" && trimmed == card.text {
        if let Some(rule) = slots.simple_genesis.map(|r| r.op) {
            return Some((format!("Rule::{rule}"), "site_genesis", "shared rule", "typed"));
        }
        if trimmed == REACTIVATE_DESERT_GENESIS_TEXT {
            return Some(("reactivates_desert_genesis=true".into(), "reactivates_desert_genesis", "shared rule", "typed"));
        }
        if let Some(kind) = slots.paid_token {
            return Some((format!("Rule::PaidToken(PaidToken::{kind})"), "site_genesis", "shared rule", "typed"));
        }
        if let Some(value) = slots.temporary_affinity {
            return Some((format!("Thresholds({})", pip_label(value,false)), "temporary_genesis_affinity", "shared rule", "typed"));
        }
    }
    if let Some(rule) = slots.printed.site_modifier && rule.covers(trimmed) {
        let spec = rule.op;
        return Some(classify(spec.emit(), "site_modifier", "typed"));
    }
    if let Some(rule) = slots.printed.site_modifier_genesis && rule.covers(trimmed) {
        let spec = rule.op;
        return Some(classify(spec.emit(), "site_modifier_genesis", "typed"));
    }
    if let Some(rule) = slots.printed.site_trigger && rule.covers(trimmed) {
        let spec = rule.op;
        return Some(classify(spec.emit(), "site_trigger", "typed"));
    }
    if let Some(placement) = slots.printed.placement.map(|r| r.op)
        && covers(&card.text, trimmed)
    {
        return Some(classify(format!("SitePlacement::{placement}"), "site_placement", "typed"));
    }
    // The source printing is checked during emission. A reused activation
    // owns its bound line and the ledger fragments of that line.
    if let Some(ArtifactActivation::Declared(_, printed, activation)) = slots.artifact_activation {
        if activation.equipment() {
            let quotation = printed.split_once(['"', '“']).map(|(_, body)| body.trim_end_matches(['"', '”']));
            if covers(printed, text) || quotation == Some(text)
                || printed.split_once(" and has ").is_some_and(|(grant, ability)| {
                    grant == text || covers(&format!("and has {ability}"), text)
                })
            {
                return Some((activation.emit(), "artifact_activation", "authored parameter", "typed"));
            }
        }
        if covers(printed, trimmed) || explicit_split_clause(printed, trimmed) {
            return Some(classify(activation.emit(), "artifact_activation", "typed"));
        }
    }
    if let Some(rule) = slots.printed.site_trigger_genesis && rule.text == trimmed {
        let spec = rule.op;
        return Some(classify(spec.emit(), "site_trigger_genesis", "typed"));
    }
    if let Some(rule) = slots.printed.artifact && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "artifact_ability", "typed"));
    }
    if let Some(rule) = slots.printed.minion_passive && covers(rule.text, trimmed) {
        return Some(classify(rule.op.emit(), "minion_passive", "typed"));
    }
    if let Some((line, spec)) = &slots.minion_deathrite
        && trimmed.starts_with("Deathrite →") && covers(line, trimmed)
    {
        return Some(classify(spec.emit(), "minion_deathrite", "typed"));
    }
    if let Some(rule) = slots.printed.minion_condition && covers(rule.text, trimmed) {
        return Some(classify(rule.op.emit(), "minion_condition", "typed"));
    }
    if let Some(rule) = slots.printed.unit_genesis && (trimmed == rule.text || trimmed.strip_prefix("Charge ") == Some(rule.text) && card.text.lines().any(|l| l == "Charge")) {
        return Some(classify(rule.op.emit(), "unit_genesis", "typed"));
    }
    if let Some(rule) = slots.printed.unit_rule_deathrite && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "unit_rule_deathrite", "typed"));
    }
    if let Some(rule) = slots.printed.hook_deathrite && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "hook_deathrite", "typed"));
    }
    if let Some(rule) = slots.printed.hook_end_of_turn && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "hook_end_of_turn", "typed"));
    }
    if let Some(rule) = slots.printed.combat && rule.text == trimmed {
        let spec = rule.op;
        return Some(classify(spec.emit(), "combat_rule", "typed"));
    }
    if let Some(rule) = slots.printed.permanent_static && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "permanent_static_rule", "typed"));
    }
    if let Some(rule) = slots.printed.site_aura_static {
        let cursed_split = card.text == rule.text
            && (trimmed == "Artifacts here can't be dropped"
                || trimmed == "and each deals 1 damage to its bearer at the end of each turn.");
        if rule.text == trimmed || cursed_split {
            return Some(classify(rule.op.emit(), "site_aura_static_rule", "typed"));
        }
    }
    if let Some(rule) = slots.printed.sentinel_trap && rule.text == trimmed {
        let dmg = rule.op;
        return Some((format!("sentinel_trap_damage=Some({dmg})"), "sentinel_trap_damage", "authored parameter", "typed"));
    }
    if let Some(rule) = slots.printed.minion_entry && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "minion_entry_rule", "typed"));
    }
    if let Some(rule) = slots.printed.minion_trigger && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "minion_trigger_rule", "typed"));
    }
    if let Some(rule) = slots.printed.unit_projectile && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "unit_projectile_rule", "typed"));
    }
    if let Some(rule) = slots.printed.turn_choice && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "turn_choice_rule", "typed"));
    }
    if let Some(rule) = slots.printed.genesis_zone && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "genesis_zone_rule", "typed"));
    }
    if let Some(rule) = slots.printed.search && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "search_rule", "typed"));
    }
    if let Some(rule) = slots.printed.end_turn && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "end_turn_policy", "typed"));
    }
    if let Some(rule) = slots.printed.start_turn && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "start_turn_policy", "typed"));
    }
    for &(kind, printed) in super::declarations::CARRIED_BY_BEAST_RULES {
        if card.kind == kind && card.text.lines().any(|l| l == printed && l == trimmed) {
            return Some(("carried_by_beast=true".into(), "carried_by_beast", "shared rule", "typed"));
        }
    }
    if let Some(rule) = slots.printed.kill_trigger_policy && rule.text == trimmed {
        return Some(classify(rule.op.emit(), "kill_trigger_policy", "typed"));
    }
    if let Some(permission) = slots.printed.named_at(card, key, text) {
        use crate::dsl::printed::NamedPermission::*;
        let meaning = match permission {
            ImmutableSite => "SiteBoardRule::Immutable".into(),
            ProtectOwnSite => format!("{permission}=true"),
            AlternateMinionCost => format!("{permission}={ALTERNATE_MINION_COST} (ignore threshold)"),
            // The keyword projector owns Fire Spellcaster.
            FireSpellcasterSite => return None,
        };
        return Some((meaning, permission.binding(), "shared rule", "typed"));
    }
    if let Some(rule @ ArtifactActivation::Discount { printed, .. }) = &slots.artifact_activation && printed.as_ref() == trimmed {
        return Some((rule.emit(), "relic_discount", "authored parameter", "typed"));
    }
    if let Some((_, rule)) = slots.strikes.iter().copied().find(|(line,_)| *line == trimmed) {
        return Some((format!("{rule:?}"), rule.method(), "authored parameter", "typed"));
    }
    if card.kind == "Minion" && card.required_region() == Some("underground")
        && card.has(crate::dsl::traits::Property::CastFromCemetery)
        && trimmed == "Must be cast burrowed, but may be cast from the cemetery." && card.clause(trimmed)
    {
        return Some(("required_cast_region=Some(Region::Underground), casts_minion_from_cemetery=true".into(), "required_cast_region", "authored parameter", "typed"));
    }
    if let Some(r) = card.required_region() {
        let (expected_text, region) = match r {
            "underwater" => ("Must be cast submerged.", "Region::Underwater"),
            "underground" => ("Must be cast burrowed.", "Region::Underground"),
            "surface" => ("Must be cast on the surface.", "Region::Surface"),
            "void" => ("Must be cast in the void.", "Region::Void"),
            _ => ("", ""),
        };
        if !expected_text.is_empty() && trimmed == expected_text && card.clause(trimmed) {
            return Some((format!("required_cast_region=Some({region})"), "required_cast_region", "authored parameter", "typed"));
        }
    }
    if card.kind == "Minion"
        && card.has(crate::dsl::traits::Property::CastFromCemetery)
        && trimmed == "May be cast from your cemetery."
        && card.clause(trimmed)
    {
        return Some(("casts_minion_from_cemetery=true".into(), "casts_minion_from_cemetery", "authored parameter", "typed"));
    }
    if card.kind == "Minion"
        && trimmed == "Charge, Can't attack sites"
        && card.clause(trimmed)
        && set(&card.keywords["charge"])
        && card.has(crate::dsl::traits::Property::CantAttackSites)
    {
        return Some(("Keywords::CHARGE | Keywords::CANT_ATTACK_SITES".into(), "printed_keywords", "printed attribute", "typed"));
    }
    if let Some((line, bonus)) = &slots.bearer_movement && trimmed == line.as_ref() {
        return Some((format!("ArtifactAbility::BearerMovementBonus {{ bonus: {bonus} }}"), "artifact_ability", "shared rule", "typed"));
    }
    if let Some(turns) = slots.aura_duration && trimmed == format!("Lasts {turns} of your turns.") {
        return Some((format!("aura_duration={turns}"), "aura_duration", "authored parameter", "typed"));
    }
    if card.kind == "Aura" {
        if let Some(PrintedRule { text: printed, op: rule, .. }) = slots.printed.aura {
            let flat = rule.to_string().split_whitespace().collect::<Vec<_>>().join(" ");
            if covers(&card.text, trimmed)
                || printed.contains(trimmed) && (
                    trimmed == "Minions occupying affected sites lose Airborne and are Immobile."
                    || trimmed == "When the star falls, you may summon a minion from your hand atop an affected site."
                    || trimmed == "It strikes each other unit where it lands."
                    || trimmed == "At the end of your turn, summon a Foot Soldier token to each affected enemy site with no units."
                    || trimmed == "At the end of your turn, deal 3 damage to a random unit atop affected sites, then you may move Thunderstorm one step."
                ) {
                return Some((format!("Behavior::{flat}"), "aura_behavior", "authored parameter", "typed"));
            }
        }
        if trimmed == "At the end of your turn, summon a Foot Soldier token to each affected enemy site with no units." && card.text.replace('\n', " ").contains(trimmed) {
            return Some(("Behavior::EndTurn(SummonAtEachEmptyEnemySite(named::FootSoldier), Finish)".into(), "aura_behavior", "authored parameter", "typed"));
        }
        if let Some(PrintedRule {
            text: printed,
            op: variant,
            ..
        }) = slots.printed.start_destroy
            && covers(printed, trimmed)
            && trimmed.starts_with("At the start of your turn, destroy ")
        {
            return Some((
                format!("StartDestroyAura::{variant}"),
                "start_destroy_aura",
                "shared rule",
                "typed",
            ));
        }
        if let Some([center, orthogonal, diagonal]) = slots.printed.eruption(card, key, text) {
            return Some((format!("aura_turn::rite_of_eruption({center}, {orthogonal}, {diagonal})"), "aura_behavior", "authored parameter", "typed"));
        }
        if let Some(PrintedRule {
            text: printed,
            op: rule,
            ..
        }) = slots.printed.water_aura
            && covers(printed, trimmed)
        {
            return Some((
                format!("WaterAuraRule::{rule}"),
                "water_aura_rule",
                "shared rule",
                "typed",
            ));
        }
        if let Some(rule) = slots.printed.wall.map(|r| r.op)
            && (covers(&card.text, trimmed)
                || card.text.split("\n\n").any(|line| covers(line, trimmed)))
        {
            return Some((format!("WallRule::{rule}"), "wall_rule", "shared rule", "typed"));
        }
        if (trimmed == "Mortals here are disabled and each give +1 power to all Faeries here." || trimmed == "Dispel if there are no Faeries here.") && card.text == "Mortals here are disabled and each give +1 power to all Faeries here. Dispel if there are no Faeries here." {
            return Some(("AuraFieldRule::MidsummerFaerieMortal".into(), "aura_field_rule", "shared rule", "typed"));
        }
    }
    if let Some((printed,rule)) = slots.damage_trap && printed == trimmed {
        return Some((format!("{rule:?}"), "trap_damage", "authored parameter", "typed"));
    }
    if let Some(policy) = slots.printed.site_end_of_turn(card, key, text) {
        let meaning = match policy {
            SiteEndOfTurn::OccupiedLifeLoss(loss) => format!("site_end_of_turn::defiler_spire({loss})"),
            SiteEndOfTurn::SubmergeByTotalPower(power) => format!("site_end_of_turn::thin_ice({power})"),
        };
        return Some((meaning, "site_end_of_turn", "shared rule", "typed"));
    }
    if let Some(rule) = slots.printed.omphalos && covers(rule.text, trimmed) {
        return Some((format!("omphalos_elements={}", rule.op), "omphalos_elements", "shared rule", "typed"));
    }
    if let Some(rule) = slots.printed.cradle && covers(rule.text, trimmed) {
        return Some((format!("casts_top_dragon_discount={}", rule.op), "casts_top_dragon_discount", "shared rule", "typed"));
    }
    if let Some(rule) = slots.printed.deathspeaker && covers(rule.text, trimmed) {
        return Some((format!("recasts_banished_dead_minion={}", rule.op), "recasts_banished_dead_minion", "shared rule", "typed"));
    }
    if let Some(v) = card.affinity() {
        let provides_match = match trimmed {
            "Provides (F)" => v[2] == 1,
            "Provides (A)" => v[0] == 1,
            "Provides (E)" => v[1] == 1,
            "Provides (W)" => v[3] == 1,
            "You have an additional (E)(F)(W)(A)." => v == [1;4],
            "This site provides an additional (1) and (E)(F)(W)(A)." => {
                v == [1;4]
                    && crate::effects::income(card).0 == 1
            }
            _ => false,
        };
        if provides_match && card.text.lines().any(|l| l == trimmed) {
            let label = if trimmed.contains("additional (1)") {
                format!("static_extra_mana=1, affinity_bonus={}", format_affinity(v))
            } else {
                format!("affinity_bonus={}", format_affinity(v))
            };
            return Some((label, "affinity_bonus", "authored parameter", "typed"));
        }
    }
    if let Some(rule) = slots.printed.unit_transport && (rule.text.lines().last() == Some(trimmed) || rule.text.replace("\n\n", " ") == trimmed) {
        let policy = format!("{:?}", rule.op);
        return Some(classify(format!("UnitTransport::{policy}"), "unit_transport", &policy));
    }
    if let Some(rule) = slots.printed.site_activation && rule.text == trimmed {
        let value = rule.op;
        let value = value.to_string();
        return Some(classify(format!("site_activation={value}"), "site_activation", &value));
    }
    if let Some(rule) = slots.printed.death_life && rule.text == trimmed {
        let value = rule.op.to_string();
        return Some(classify(format!("death_life_rule={value}"), "death_life_rule", &value));
    }
    if let Some(rule) = slots.printed.deck_look && rule.text == trimmed {
        return Some(classify(format!("deck_look_rule={}", rule.op), "deck_look_rule", "typed"));
    }
    if trimmed == card.text {
        macro_rules! policy {
            ($method:literal, $table:ident) => {
                if let Some(PrintedRule { op: value, .. }) = slots.printed.$table {
                    return Some(classify(format!("{}={value}", $method), $method, &value.to_string()));
                }
            };
        }
        policy!("single_site_placement", site_placement);
        policy!("start_destroy_aura", start_destroy);
        policy!("site_static_rule", site_static);
        policy!("site_genesis_rule", site_genesis);
        policy!("water_aura_rule", water_aura);
        policy!("site_board_rule", site_board);
        policy!("unit_transport_ongoing", transport_ongoing);
        policy!("casts_top_dragon_discount", cradle);
        policy!("recasts_banished_dead_minion", deathspeaker);
        policy!("extends_surface_range", surface_range);
    }
    if let Some(rule) = slots.printed.egg && rule.text == trimmed {
        let value = format!("Egg {{ life_delta: {} }}", rule.op);
        return Some(classify(format!("egg_rule={value}"), "egg_rule", &value));
    }
    if let Some(rule) = slots.printed.equipment_range && (trimmed == rule.text
        || trimmed == "Bearer has Ranged" && rule.text.starts_with("Bearer has Ranged and ")) {
        let range = rule.op;
        return Some(classify(format!("equipment_ranged_range={range}"), "equipment_ranged_range", &range.to_string()));
    }
    None
}

#[path="flow.rs"]
pub(crate) mod flow;
#[path="rule.rs"]
pub(crate) mod rule;
#[path="abstract_rules.rs"]
mod abstract_rules;
pub fn pilot_review(cards:&[Card], bindings:&[Slots], ledger:&str, index:&str, evidence:&[crate::effects::ProgramEvidence])->String {
    review_and_analysis(cards,bindings,ledger,index,evidence).0
}
pub fn review_and_analysis(
    cards: &[Card],
    bindings: &[Slots],
    ledger: &str,
    index: &str,
    evidence: &[crate::effects::ProgramEvidence],
) -> (String,String,String) {
    let index: Value = serde_json::from_str(index).unwrap();
    let owners = index["clauses"].as_array().unwrap();
    let Projection { pilot, rows, audit, .. } = project(cards,bindings,app_clauses(ledger),owners,evidence);
    let mut wire = String::new();
    for row in rows {
        writeln!(wire, "{}", serde_json::to_string(&row).unwrap()).unwrap();
    }
    (pilot, wire, audit)
}

#[derive(Default, Debug)]
pub(crate) struct Clause<'a> {
    pub card: &'a str,
    pub hook: &'a str,
    pub ordinal: &'a str,
    pub clause: &'a str,
    pub rulings: &'a str,
    pub source: &'a str,
    pub route: &'a str,
    pub handler: &'a str,
    pub policy: &'a str,
    pub checkpoint: &'a str,
    pub scenarios: &'a str,
}

pub(crate) fn app_clauses(ledger: &str) -> impl Iterator<Item=Clause<'_>> {
    ledger.lines().skip(1).map(|line| {
        let fields: Vec<_> = line.split('\t').collect();
        Clause {
            card: fields[1],
            hook: fields[2],
            ordinal: fields[3],
            clause: fields[4],
            rulings: fields[6],
            source: fields[8],
            route: fields[10],
            handler: fields[11],
            policy: fields[12],
            checkpoint: fields[13],
            scenarios: fields[14],
        }
    })
}

pub(crate) struct Projection {
    pub pilot: String,
    pub rows: Vec<crate::domain::Ability>,
    pub audit: String,
    pub plans: std::collections::BTreeMap<String, rule::Plan>,
}

pub(crate) fn project<'a>(
    cards: &[Card],
    bindings: &[Slots],
    ledger: impl IntoIterator<Item=Clause<'a>>,
    owners: &[Value],
    evidence: &[crate::effects::ProgramEvidence],
) -> Projection {
    let mut plans = std::collections::BTreeMap::new();
    let mut families = std::collections::BTreeMap::new();
    let mut analysis = Vec::new();
    assert_eq!(cards.len(), evidence.len());

    let mut out = String::from("card\tkind\tline\tinstruction\tkey\trulings\tmeaning\tgenerated\tcheckpoint\tpolicy\tnative\tclause_index_owner\ttests\troute\tdisposition\tstatus\n");
    assert_eq!(cards.len(), bindings.len());
    let mut by_card = std::collections::BTreeMap::<_, Vec<_>>::new();
    for row in ledger {
        by_card.entry(row.card).or_default().push(row);
    }
    let mut tracked: Vec<_> = cards.iter().zip(bindings).zip(evidence).collect();
    tracked.sort_by_key(|((card, _), _)| &card.name);
    for ((card, slots), ev) in tracked {
        let name = &card.name;
        let rows = by_card.remove(name.as_str()).unwrap_or_default();
        if rows.is_empty() {
            abstract_rules::base(&mut analysis,card);
            assert!(
                card.text.trim().is_empty(),
                "card {name} has no clause rows but non-empty ability text: {:?}",
                card.text
            );
            writeln!(out, "{name}\t{}\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\tno clause\tno clause",card.kind).unwrap();
        }
        let mut seen = BTreeSet::new();
        let mut entries = Vec::new();
        for (i, line) in card.text.lines().enumerate().filter(|(_, s)| !s.is_empty()) {
            let source = slots.sources.iter().find(|(n,_)| *n == i).map(|(_,v)| v);
            let (meaning, generated, disposition) = match source {
                Some(Bound::Magic((target, rule))) => (format!("{target:?} → {rule:?}"), "magic_rule".into(), "shared rule"),
                Some(Bound::Targeted(plan, part)) => (part.describe(*plan), "targeted".into(), "authored program"),
                Some(Bound::Immediate(id)) => (IMMEDIATE_MAGIC_RULES[*id].2.emit(), "immediate_magic".into(), "shared rule"),
                Some(Bound::ShotRule(_) | Bound::ShotRecast) => (format!("{:?}", slots.shot_rule().unwrap()), "shot_rule".into(), "authored parameter"),
                Some(Bound::ShotTrigger(rule)) => (format!("{rule:?}"), "shot_trigger".into(), "authored parameter"),
                Some(Bound::PromptedGenesis(rule)) => (format!("{rule:?}"), "prompted_genesis".into(), "authored parameter"),
                Some(Bound::ZonePlan(plan)) => (format!("{plan:?}"), "zone_plan".into(), "authored parameter"),
                Some(Bound::UnitActivated(id)) => (UNIT_ACTIVATED_RULES[*id].2.emit(), "unit_activated".into(), "shared rule"),
                Some(Bound::UnitAbility(id)) => (UNIT_RULE_ABILITIES[*id].2.emit(), "unit_rule_ability".into(), "shared rule"),
                Some(Bound::Aim(plan)) => (format!("{plan:?}"), "aim".into(), "authored parameter"),
                Some(Bound::Direct(Instruction::Lives(n))) =>
                    (format!("{n} lives, {} preventions per occurrence", slots.preventions.unwrap()), "death_preventions".to_owned(), "authored parameter"),
                Some(Bound::Direct(Instruction::Determine(rule))) =>
                    (format!("{rule:?} while active"), rule.method().to_owned(), "shared rule"),
                Some(Bound::Reveal(phase)) =>
                    (emit_reveal(slots.reveals[*phase].as_ref().unwrap()), format!("{}_reveal", REVEAL_PHASES[*phase].0), "authored parameter"),
                Some(Bound::Resolution(id)) => (format!("{:?}", DEFINITIONS[*id].1), "resolution".into(), "authored program"),
                Some(Bound::Sequence(id)) => (format!("{:?}", SEQUENCES[*id].first), "sequence".into(), "authored program"),
                Some(Bound::Cast(rules)) => (format!("{rules:?}"), "cast permissions".into(), "shared rule"),
                Some(Bound::NextCast(filter)) => (format!("Next {filter:?} cast here this turn costs one less and ignores threshold"), "NextCast".into(), "shared rule"),
                Some(Bound::TapSite) => ("Tap to play or draw a site".into(), "avatar_site_action".into(), "shared rule"),
                Some(Bound::MarkedCast(squares, discount)) => (format!("Mark {squares} random squares on setup; once per turn cast a minion to one for {discount} less"), "marked_cast_policy".into(), "shared rule"),
                Some(Bound::Require(r)) =>
                    (format!("Zero power unless adjacent to allied {r:?}"), "zero_unless_adjacent".into(), "shared rule"),
                Some(Bound::When(c, k)) =>
                    (format!("{k:?} while {c:?}"), "conditional_keywords".into(), "shared rule"),
                Some(Bound::Grant(g)) => {
                    let binding = if line == super::declarations::VERTICAL_WRAP_CLAUSE {
                        "minion_grants+allies_wrap_vertical"
                    } else { "minion_grants" };
                    (selectors::review(*g), binding.into(), "shared rule")
                }
                Some(Bound::Copy(requirement)) =>
                    (format!("CopySource::{requirement:?}"), "entry_copy_rule".into(), "shared rule"),
                Some(Bound::TakeThenBottom(n)) =>
                    (format!("Look at up to {n} spells"), "take_then_bottom".into(), "shared rule"),
                Some(Bound::Delayed(program)) =>
                    (format!("Sleep until hurt: {:?}", program.choose), "delayed_program".into(), "guarded search"),
                None => continue,
            };
            let line = match (source, line) {
                (Some(Bound::Cast(_)), "Voidwalk. Must be cast to a corner.") => "Must be cast to a corner.",
                _ => line,
            };
            // The legacy clause ledger joins Ward and the following activation.
            let line = if matches!(source, Some(Bound::UnitActivated(_))) && card.text.lines().any(|l| l == "Ward") {
                rows.iter().find(|row| row.clause.strip_prefix("Ward ") == Some(line))
                    .map_or(line, |row| row.clause)
            } else { line };
            let resolution_keys;
            let keys: &[&str] = match source {
                Some(Bound::Resolution(id)) => {
                    resolution_keys = DEFINITIONS[*id].1.fragments().iter().map(|&(key, _)| key).collect::<Vec<_>>();
                    &resolution_keys
                }
                Some(Bound::Sequence(id)) => SEQUENCES[*id].keys(),
                Some(Bound::ZonePlan(plan)) => plan.keys(),
                Some(Bound::ShotRule(shot_rule::ops::ShotRule::Explode { .. })) => &["Cast/0", "Cast/1"],
                Some(Bound::ShotRecast | Bound::Targeted(_, targeted::Part::Effect)) => &["Cast/1"],
                Some(Bound::ShotRule(_) | Bound::Targeted(..) | Bound::Magic(_) | Bound::Immediate(_)) => &["Cast/0"],
                Some(Bound::ShotTrigger(shot_trigger::ops::ShotTrigger::DistinctDirections { .. })) => &["Trap/0"],
                Some(Bound::ShotTrigger(shot_trigger::ops::ShotTrigger::DragOnHit { .. })) => &["Activated/0", "Activated/1", "Activated/2"],
                Some(Bound::PromptedGenesis(_)) => &["Genesis/0"],
                Some(Bound::MarkedCast(..)) => &["Setup/0", "Static/0"],
                Some(Bound::TakeThenBottom(_)) => &["Cast/0", "Cast/1"],
                Some(Bound::Delayed(program)) => program.keys(),
                _ => &[],
            };
            // The paired form fragments omit the terminal punctuation in the ledger.
            let fragments = if keys == ["Triggered/0", "Triggered/1"] {
                line.strip_suffix('.').unwrap_or(line)
            } else { line };
            let mut positions = occurrence_rows(name, fragments, i+1, &rows, keys, &mut seen);
            // The ledger records a shared trigger prefix separately from its full instruction.
            if let Some(Bound::Resolution(id)) = source
                && let Some((prefix, key)) = DEFINITIONS[*id].1.repeated_trigger()
            {
                assert_eq!(line.split_once(" → ").map(|p| p.0), Some(prefix), "missing shared trigger on {name}");
                positions.extend(occurrence_rows(name, prefix, i+1, &rows, &[key], &mut seen));
            }
            for position in positions {
                let status = "typed";
                let meaning = match source {
                    Some(Bound::Delayed(program)) if rows[position].ordinal == "1" =>
                        format!("Next start if still asleep: {:?}", program.next_start.unwrap()),
                    Some(Bound::Delayed(_)) if rows[position].ordinal == "2" => "Shuffle after searching".into(),
                    Some(Bound::Sequence(id)) if rows[position].ordinal == "1" => format!("{:?}", SEQUENCES[*id].then),
                    _ => meaning.clone(),
                };
                let instruction = if matches!(source, Some(Bound::ZonePlan(_) | Bound::ShotTrigger(_) | Bound::ShotRule(_))) {
                    rows[position].clause
                } else {
                    line
                };
                entries.push((i, position, instruction, meaning, generated.clone(), disposition, status));
            }
        }
        for (position, row) in rows.iter().enumerate() {
            let key = format!("{}/{}", row.hook, row.ordinal);
            if !seen.insert(key.clone()) { continue; }
            let mut hits = card.text.lines().enumerate().filter(|(_, l)| l.contains(row.clause));
            let line = hits.next().filter(|_| hits.next().is_none()).map_or(usize::MAX, |(i,_)| i);
            let (meaning, generated, disposition, status) = if row.route == "Inert" {
                ("-".into(), "-".into(), "inert", "inert")
            } else if row.hook == "EndOfTurn" && row.ordinal == "0"
                && card.text.trim().lines().last() == Some(row.clause)
                && matches!(ev.operations[4].as_slice(),
                    [crate::operand::Operand::Area(..)] |
                    [crate::operand::Operand::UntapUnit(crate::operand::Subject::NearbyAllies(_))])
                && !ev.incomplete[4]
            {
                // Native settlement and artifact scheduling both read this single CARD_IR operation.
                let (meaning, binding) = program_projection(ev, row.hook, row.ordinal).expect("bound end operation");
                (meaning, binding.into(), "authored program", "typed")
            } else if row.route == "Program" {
                if let Some((m, g)) = program_projection(ev, row.hook, row.ordinal) {
                    (m, g.into(), "authored program", "typed")
                } else {
                    ("-".into(), "-".into(), "unmapped", "unmapped")
                }
            } else if matches!(row.hook, "Keyword" | "Static")
                && let Some((m, g)) = printed_keyword_projection(card, row.clause)
            {
                (m, g.into(), "printed attribute", "typed")
            } else if let Some((m, g, disp, status)) = declared_rule_projection(card, slots, &key, row.clause) {
                (m, g.into(), disp, status)
            } else {
                ("-".into(), "-".into(), "unmapped", "unmapped")
            };
            entries.push((line, position, row.clause, meaning, generated, disposition, status));
        }
        entries.sort_by_key(|e| e.0);
        for (i, position, line, meaning, generated, disposition, status) in entries {
                let row = &rows[position];
                let key = format!("{}/{}", row.hook, row.ordinal);
                let (meaning, generated, disposition, status) = match core_plans::projection(card, slots, &key, line) {
                    Some((meaning, method)) => (meaning, method.into(), "authored parameter", "typed"),
                    None => (meaning, generated, disposition, status),
                };
                let meaning = match (row.hook, generated.as_str()) {
                    ("Cast", "take_then_bottom") if row.ordinal == "1" => "Take one into hand and order the rest on the bottom".into(),
                    ("Setup", "marked_cast_policy") => match slots.sources.iter().find(|(n, _)| *n == i).map(|(_, b)| b) {
                        Some(Bound::MarkedCast(squares, _)) => format!("Mark {squares} random squares during setup"),
                        _ => meaning,
                    },
                    ("Static", "marked_cast_policy") => match slots.sources.iter().find(|(n, _)| *n == i).map(|(_, b)| b) {
                        Some(Bound::MarkedCast(_, discount)) => format!("Once on your turn cast a minion to a marked square for {discount} less"),
                        _ => meaning,
                    },
                    _ => meaning,
                };
                let owner = owners.iter().find(|item| {
                    let k = &item["key"];
                    k["card"] == name.as_str() && k["hook"] == row.hook && k["ordinal"] == row.ordinal.parse::<usize>().unwrap()
                }).and_then(|item| item["generated_owner"].as_str()).unwrap_or("missing");
                let mut instruction = rule::Instruction::bind(card, slots, row, i, &key, &generated);
                if generated == "CARD_IR" {
                    instruction.bind_program_origins(card, &rows, ev);
                }
                let path = abstract_rules::record(&mut analysis, card, slots, ev, &instruction);
                let plan = rule::Plan {
                    execution: instruction.execution(ev, i),
                    rule: instruction.rule,
                    flow: flow::describe(&instruction),
                    projector: path,
                    operand: meaning.clone(),
                };
                assert!(plans.insert(format!("{name}#{key}"), plan).is_none(),
                    "duplicate plan on {name}#{key}");
                let entry = families.entry((generated.clone(),path,row.route))
                    .or_insert_with(|| (0usize, std::collections::BTreeSet::new()));
                entry.0 += 1;
                entry.1.insert((row.source, row.handler));
                let native = if row.route != "Native" { "n/a".into() }
                    else if matches!(row.handler, "" | "-") { "missing".into() }
                    else { format!("{}#{}", row.source, row.handler) };
                let i = if generated == "unit_activated" && !card.text.contains(line) { usize::MAX } else { i };
                writeln!(out, "{name}\t{}\t{}\t{line}\t{key}\t{}\t{meaning}\t{generated}\t{}\t{}\t{native}\t{owner}\t{}\t{}\t{disposition}\t{status}",
                    card.kind, i.checked_add(1).map_or("-".into(), |n| n.to_string()), if row.rulings.is_empty() {"none"} else {row.rulings}, row.checkpoint, row.policy, row.scenarios, row.route).unwrap();
        }
        assert_eq!(seen.len(), rows.len(), "unmapped or duplicate ledger key for {name}");
    }
    assert!(by_card.is_empty());
    let mut audit = String::from("binding\tprojector\troute\tclauses\tconsumers\n");
    for ((family,path,route),(count,handlers)) in families {
        writeln!(audit, "{family}\t{path}\t{route}\t{count}\t{}",handlers.len()).unwrap();
    }
    Projection { pilot: out, rows: analysis, audit, plans }
}

#[test]
fn repeated_instructions_need_distinct_approved_keys() {
    let rows = ["0","1"].map(|ordinal| Clause { card:"Renamed", hook:"Cast", ordinal, clause:"Draw.", ..Default::default() });
    let resolve = |text, keys: &[&str], seen: &mut BTreeSet<String>| {
        occurrence_rows("Renamed", text, 1, &rows, keys, seen)
    };
    let mut seen = BTreeSet::new();
    assert!(std::panic::catch_unwind(|| resolve("Draw.", &[], &mut BTreeSet::new())).is_err());
    assert!(std::panic::catch_unwind(|| resolve("Unknown.", &[], &mut BTreeSet::new())).is_err());
    assert!(std::panic::catch_unwind(|| resolve("Draw. Draw.", &["Cast/0"], &mut BTreeSet::new())).is_err());
    assert_eq!(resolve("Draw.", &["Cast/1"], &mut seen), [1]);
    assert!(std::panic::catch_unwind(|| resolve("Draw.", &["Cast/1"], &mut seen.clone())).is_err());
    assert_eq!(resolve("Draw.", &["Cast/0"], &mut seen), [0]);
}

#[test]
fn independent_instructions_validate_before_narrowing() {
    let text = |rule| INSTRUCTIONS.iter().find(|(_, op)| *op == rule).unwrap().0;
    let cat = text(Instruction::Determine(RandomRule::OpposingByUnitController));
    let lives = text(Instruction::Lives(9));
    let bearer = text(Instruction::Determine(RandomRule::AllByBearerController));
    let make = |text: &str, kind: &str| -> Card {
        serde_json::from_value(serde_json::json!({"name":"Renamed","type":kind,"text":text,"keywords":{},"script":{}})).unwrap()
    };
    let line = "your top spell. If it’s a Beast or Undead, summon it here.";
    let both = REVEAL_PHASES.map(|(_, prefix)| format!("{prefix}{line}")).join("\n");
    let card = make(&format!("{lives}\n{cat}\n{both}"), "Minion");
    let slots = instructions(&card);
    assert!(slots.reveals.iter().all(Option::is_some));
    assert_eq!(slots.reveals[0], slots.reveals[1]);
    assert!(std::panic::catch_unwind(|| instructions(&make(&format!("{both}\n{both}"), "Minion"))).is_err());
    for (text, count, random) in [
        (format!("{cat}\n{lives}"), Some(8), true),
        (format!("{lives}\n{cat}"), Some(8), true),
        (cat.into(), None, true), (lives.into(), Some(8), false), (String::new(), None, false)
    ] {
        let slots = instructions(&make(&text, "Minion"));
        assert_eq!((slots.preventions, slots.random.is_some()), (count, random));
    }
    for (text, kind) in [(format!("{lives}\n{lives}"),"Minion"), (format!("{cat}\n{cat}"),"Minion"),
        (format!("{cat} Also draw."),"Minion"), (cat.into(),"Artifact"), (bearer.into(),"Minion")] {
        assert!(std::panic::catch_unwind(|| instructions(&make(&text, kind))).is_err());
    }
    for n in [0, 1, 3, 9, 255, 256] {
        let mut slots = Slots::default();
        let result = slots.bind("Minion", Instruction::Lives(n));
        assert_eq!(result.is_ok(), (1..=255).contains(&n));
        if result.is_ok() {
            assert_eq!(slots.preventions, Some((n-1) as u8));
            assert!(slots.bind("Minion", Instruction::Lives(9)).is_err());
        }
    }
}

// Consume the entire clause. A changed destination or extra instruction needs review.
const REVEAL_PHASES: [(&str, &str); 2] = [
    ("start", "At the start of your turn, reveal "),
    ("end", "At the end of your turn, reveal "),
];

#[derive(Debug, PartialEq, Eq)]
enum DeckOwner { Controller, Opponent }
#[derive(Debug, PartialEq, Eq)]
enum Entry { SummonHere, MaySummonHere }
#[derive(Debug, PartialEq, Eq)]
enum Rest { Keep, Bottom }

#[derive(Debug, PartialEq, Eq)]
enum PrintedMinions {
    All,
    Any(Vec<&'static str>),
    Both(&'static str, &'static str),
    Neither(Vec<&'static str>),
}

#[derive(Debug, PartialEq, Eq)]
struct Reveal {
    deck: DeckOwner,
    filter: PrintedMinions,
    entry: Entry,
    rest: Rest,
}

fn reveal_top(body: &str) -> Option<Reveal> {
    let text = body.replace('’', "'");
    let (deck, condition) = text.split_once(". If it's ")?;
    let (subject, effect) = condition.split_once(", ")?;
    let deck = match deck {
        "your topmost spell" | "your top spell" => DeckOwner::Controller,
        "opponent's top spell" | "opponent's topmost spell" => DeckOwner::Opponent,
        _ => return None,
    };
    let (summon, rest) = match effect.strip_suffix(" Otherwise, put it at the bottom of the deck.") {
        Some(summon) => (summon, Rest::Bottom),
        None => (effect, Rest::Keep),
    };
    let entry = match summon {
        "summon it here." => Entry::SummonHere,
        "you may summon it here." => Entry::MaySummonHere,
        _ => return None,
    };
    Some(Reveal { deck, filter: reveal_filter(subject)?, entry, rest })
}

fn reveal_filter(subject: &str) -> Option<PrintedMinions> {
    use PrintedMinions::*;
    let tribe = |name: &str| MINION_TRIBES.into_iter().find(|&t| t == name);
    if subject == "a minion" { return Some(All); }
    if let Some(pair) = subject.strip_prefix("both ") {
        let (a, b) = pair.split_once(" and ")?;
        return Some(Both(tribe(a)?, tribe(b)?));
    }
    if let Some(name) = subject.strip_prefix("a non-") {
        return Some(Neither(vec![tribe(name.strip_suffix(" minion")?)?]));
    }
    if let Some(names) = subject.strip_prefix("a minion that's neither ") {
        if !names.contains(" nor ") { return None; }
        return Some(Neither(names.split(" nor ").map(tribe).collect::<Option<_>>()?));
    }
    let names = subject.strip_prefix("an ").or_else(|| subject.strip_prefix("a "))?;
    Some(Any(names.split(" or ").map(tribe).collect::<Option<_>>()?))
}

fn emit_reveal(rule: &Reveal) -> String {
    use PrintedMinions::*;
    let mut out = format!("reveal_top({:?})", rule.deck);
    match &rule.filter {
        All => write!(out, ".minions({:?})", rule.entry).unwrap(),
        filter => {
            let expr = match filter {
                Both(a, b) => format!("Both(crate::tribes::{a}, crate::tribes::{b})"),
                Any(names) | Neither(names) => {
                    let variant = if matches!(filter, Any(_)) { "Any" } else { "Neither" };
                    let mut union = format!("crate::tribes::{}", names[0]);
                    for name in &names[1..] { write!(union, ".or(crate::tribes::{name})").unwrap(); }
                    format!("{variant}({union})")
                }
                All => unreachable!(),
            };
            write!(out, ".filtered(crate::tribes::Filter::{expr}, {:?})", rule.entry).unwrap();
        }
    }
    if rule.rest == Rest::Bottom { out.push_str(".rest(Bottom)"); }
    out
}

#[test]
fn ambiguous_and_partial_subtype_filters_need_review() {
    for subject in [
        "a nearby Beast", "a Beast other than this", "an allied Beast", "a Beast with power 1", "a ",
        "not a Beast", "both Undead and Beast or Angel", "a non-Undead",
        "a minion that's neither Beast", "a Beast or", "an Unknown", "a Beast and Undead",
    ] {
        assert!(reveal_filter(subject).is_none(), "{subject}");
    }
}

#[test]
fn reveal_parts_compose_and_unknown_instructions_require_review() {
    let body = "your top spell. If it’s a minion, summon it here.";
    assert_eq!(reveal_top(body).as_ref().map(emit_reveal).as_deref(),
        Some("reveal_top(Controller).minions(SummonHere)"));
    assert_eq!(reveal_top("opponent's top spell. If it's a minion, you may summon it here. Otherwise, put it at the bottom of the deck.").as_ref().map(emit_reveal).as_deref(),
        Some("reveal_top(Opponent).minions(MaySummonHere).rest(Bottom)"));
    assert!(reveal_top(&format!("{body} Draw a card.")).is_none());
    assert!(reveal_top(&body.replace("here", "nearby")).is_none());
    assert!(reveal_top(&body.replace("minion", "Beast and Undead")).is_none());
}

/// Symbolic operands at authoring time. The emitted rule carries the resolved CardId.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutputCard {
    Skeleton,
    FootSoldier,
    Shoggoth,
    Hellhounds,
    HorribleHybrids,
}

impl OutputCard {
    /// The Rust symbol omits spaces. Evidence always uses the catalogue spelling.
    fn name(self) -> &'static str {
        match self {
            Self::Skeleton => "Skeleton",
            Self::FootSoldier => "Foot Soldier",
            Self::Shoggoth => "Shoggoth",
            Self::Hellhounds => "Hellhounds",
            Self::HorribleHybrids => "Horrible Hybrids",
        }
    }
}

fn named_targets(cards: &[Card], out: &mut String) {
    for &(kind, name, text) in super::declarations::NAMED_SUMMONS {
        assert!(cards.iter().any(|card| card.kind == kind && card.name == name && card.text == text),
            "review {name} named summons");
    }
    let mut targets = BTreeSet::from_iter(super::declarations::NAMED_TARGETS.iter().copied());
    for (_, names) in super::declarations::COLLECTION_GENESIS {
        targets.extend(names.iter().map(|&name| ("Minion", name)));
    }
    out.push_str("#[allow(non_upper_case_globals)]\npub mod named {\n    use crate::cards::CardId;\n");
    let mut symbols = BTreeSet::new();
    for (kind, name) in targets {
        let id = cards.iter().position(|card| card.kind == kind && card.name == name)
            .unwrap_or_else(|| panic!("missing {kind} target {name}"));
        let symbol = name.replace(' ', "");
        assert!(symbols.insert(symbol.clone()), "duplicate target symbol {symbol}");
        writeln!(out, "    pub const {symbol}: CardId = CardId({id});").unwrap();
    }
    out.push_str("}\n");
}

#[test]
fn reused_artifact_activations_share_the_emitted_rule_and_projection() {
    use crate::dsl::book::{BullWhip, FerrymansCoin, HolyWater, SilverBullet};
    let mut cards = crate::catalogue();
    let first = cards.len();
    let quoted = format!("\"{}\"", SilverBullet::TEXT.replace('"', "\"\""));
    let cases = [
        (BullWhip::TEXT, BullWhip::TEXT, "0"),
        (SilverBullet::TEXT, quoted.as_str(), "0"),
        (HolyWater::TEXT, HolyWater::TEXT.strip_prefix("Bearer has \"").unwrap().trim_end_matches('"'), "0"),
        (FerrymansCoin::TEXT, "Banish this coin → Gain (1)", "0"),
        (FerrymansCoin::TEXT, "or banish up to three cards from any cemetery.", "1"),
    ];
    for (i, (line, _, _)) in cases.iter().enumerate() {
        cards.push(serde_json::from_value(serde_json::json!({
            "name": format!("Renamed {i}"), "type": "Artifact",
            "text": format!("Ward\n\n{line}"), "keywords": {"ward":true}
        })).unwrap());
    }
    let slots = bind_cards(&cards);
    let mut generated = String::new();
    artifact_activations(&cards, &slots, &mut generated);
    for (i, (_, clause, ordinal)) in cases.into_iter().enumerate() {
        let id = first + i;
        let card = &cards[id];
        let ability = slots[id].artifact_activation.as_ref().unwrap().emit();
        assert!(generated.contains(&format!("{id} => Some({ability}), // {}", card.name)));
        let rows = [
            Clause { card: &card.name, hook: "Keyword", ordinal: "0", clause: "Ward", route: "Native", ..Default::default() },
            Clause { card: &card.name, hook: "Activated", ordinal, clause, route: "Native", ..Default::default() },
        ];
        let review = project(&cards[id..=id], &slots[id..=id], rows, &[], &[Default::default()]);
        assert_eq!(review.pilot.matches("\tartifact_activation\t").count(), 1);
        assert_eq!(review.plans[&format!("{}#Activated/{ordinal}", card.name)].operand, ability);
    }
}

#[test]
fn artifact_activation_binding_rejects_duplicate_and_competing_instructions() {
    use crate::dsl::book::{BullWhip, Toolbox};
    for second in [BullWhip::TEXT, Toolbox::TEXT] {
        let card: Card = serde_json::from_value(serde_json::json!({
            "name": "Renamed", "type": "Artifact", "keywords": {},
            "text": format!("{}\n\n{second}", BullWhip::TEXT)
        })).unwrap();
        assert!(std::panic::catch_unwind(|| instructions(&card)).is_err());
    }
}

fn artifact_activations(cards: &[Card], slots: &[Slots], out: &mut String) {
    use super::declarations::ARTIFACT_ACTIVATIONS;
    for &(source, clause, rule) in ARTIFACT_ACTIVATIONS {
        assert!(cards.iter().zip(slots).any(|(card, slot)| {
            card.kind == "Artifact" && card.name == source && card.clause(clause)
                && matches!(slot.artifact_activation, Some(ArtifactActivation::Declared(owner, text, op))
                    if owner == source && text == clause && op == rule)
        }), "review activated ability on {source}");
    }
    out.push_str("    pub(crate) fn artifact_activation(self) -> Option<crate::artifact_activation::Ability> {\n        use crate::artifact_activation::{Ability, Equipment, Relic};\n        use crate::cards::Elements;\n        match self.0 {\n");
    for (id, slot) in slots.iter().enumerate() {
        if let Some(rule) = &slot.artifact_activation {
            writeln!(out, "            {id} => Some({}), // {}", rule.emit(), cards[id].name).unwrap();
        }
    }
    out.push_str("            _ => None,\n        }\n    }\n");
}

#[derive(Debug, Clone, Copy)]
struct Transformation { air:usize,earth:usize,fire:usize,water:usize,tribe:&'static str,flooded:bool }
fn transformation(card:&Card)->Option<Transformation> {
        if card.kind!="Site" {return None;}
        let mut clauses = card.text.lines().filter(|line| line.contains("May transform into"));
        let line=clauses.next()?;
        assert!(clauses.next().is_none(), "multiple transformations on {}", card.name);
        static RULE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
            Regex::new(r"^((?:\([AEFW]\))+) — May transform into an? ([A-Za-z]+)\. Place (flooded )?Rubble underneath\.$").unwrap()
        });
        let parts = RULE.captures(line).unwrap_or_else(|| panic!("review site transformation on {}: {line}", card.name));
        let tribe = parts.get(2).expect("captured tribe").as_str();
        let tribe = MINION_TRIBES.into_iter().find(|&name| name == tribe)
            .unwrap_or_else(|| panic!("unknown transformation tribe {tribe}"));
        let [air, earth, fire, water] = ["(A)", "(E)", "(F)", "(W)"].map(|pip| parts[1].matches(pip).count());
        let flooded = parts.get(3).is_some();
        Some(Transformation {air,earth,fire,water,tribe,flooded})
}

fn site_transforms(cards: &[Card], slots: &[Slots], out: &mut String) {
    out.push_str("    pub(crate) fn site_transform(self) -> Option<crate::ecs::identity::SiteTransform> {\n        use crate::cards::Thresholds;\n        use crate::ecs::identity::SiteTransform;\n        match self.0 {\n");
    for (id, card) in cards.iter().enumerate().filter(|(_, c)| c.kind == "Site") {
        let Some(Transformation {air,earth,fire,water,tribe,flooded})=slots[id].transformation else {continue};
        writeln!(out, "            {id} => Some(SiteTransform {{ threshold: Thresholds {{ air: {air}, earth: {earth}, fire: {fire}, water: {water} }}, tribe: crate::tribes::{tribe}, flooded_rubble: {flooded} }}), // {}", card.name).unwrap();
    }
    out.push_str("            _ => None,\n        }\n    }\n");
}

fn lance_count(text: &str) -> usize {
    text.split([',', '.', '\n']).filter(|part| part.trim() == "Lance").count()
}

#[test]
fn repeated_lances_count_only_keyword_clauses() {
    assert_eq!(lance_count("Charge, Lance"), 1);
    assert_eq!(lance_count("Lance. Genesis → Choose an allied Beast."), 1);
    assert_eq!(lance_count("Lance, Lance, Immobile"), 2);
    assert_eq!(lance_count("Genesis → Conjure a Lance token here."), 0);
}

fn emit_cast_rules(cards: &[Card], slots: &[Slots], out: &mut String) {
    use super::declarations::CastRule::*;
    let mut groups = vec![Vec::new(); cards.len()];
    for (id, slot) in slots.iter().enumerate() {
        for (_, binding) in &slot.sources {
            let Bound::Cast(rules) = binding else { continue };
            for &rule in *rules {
                assert!(!groups[id].iter().any(|r| std::mem::discriminant(r) == std::mem::discriminant(&rule)),
                    "conflicting cast rules on {}: {rule:?}", cards[id].name);
                groups[id].push(rule);
            }
        }
    }
    for (method, rule) in [
        ("replaces_avatar_on_cast", ReplaceAvatar), ("summons_evil_from_hand", SummonEvil),
        ("cast_to_water_only", WaterSite), ("cast_without_nearby_allies", WithoutNearbyAllies),
        ("cast_to_outer_columns", OuterColumn), ("cast_to_corners", Corner),
        ("cast_in_void", Void), ("cast_under_any_site", UnderAnySite),
    ] {
        writeln!(out, "    pub(crate) fn {method}(self) -> bool {{\n        match self.0 {{").unwrap();
        for (id, _) in groups.iter().enumerate().filter(|(_, g)| g.contains(&rule)) {
            writeln!(out, "            {id} => true, // {}", cards[id].name).unwrap();
        }
        out.push_str("            _ => false,\n        }\n    }\n");
    }
    out.push_str("    pub(crate) fn location_reduction(self) -> Option<(crate::casting::minion::Population, u16)> {\n        match self.0 {\n");
    for (id, group) in groups.iter().enumerate() {
        for &rule in group {
            if let Discount(population, amount) = rule {
                assert!(amount > 0);
                writeln!(out, "            {id} => Some((crate::casting::minion::Population::{population:?}, {amount})), // {}", cards[id].name).unwrap();
            }
        }
    }
    out.push_str("            _ => None,\n        }\n    }\n");
}

#[test]
fn placement_and_population_can_be_combined_or_used_independently() {
    use super::declarations::{CastRule::*, Population::*};
    let cards = ["corner", "count", "both"].map(|text| serde_json::from_value(
        serde_json::json!({"name":text, "type":"Minion", "text":text,"keywords":{},"script":{}})
    ).unwrap());
    let mut out = String::new();
    let rules: [&'static [CastRule]; 3] = [&[Corner, Void], &[Discount(HereOrAdjacent, 3)], &[WaterSite, WithoutNearbyAllies, Corner]];
    let slots = rules.map(|r| Slots { sources: vec![(0, Bound::Cast(r))], ..Slots::default() });
    emit_cast_rules(&cards, &slots, &mut out);
    let method = |name: &str| out.split_once(&format!("fn {name}(")).unwrap().1.split_once("_ =>").unwrap().0;
    assert!(method("cast_to_corners").contains("0 => true"));
    assert!(!method("cast_to_corners").contains("1 =>"));
    assert!(!method("location_reduction").contains("0 =>"));
    assert!(method("location_reduction").contains("HereOrAdjacent, 3"));
    for name in ["cast_to_water_only", "cast_without_nearby_allies", "cast_to_corners"] {
        assert!(method(name).contains("2 => true"));
    }
}

pub fn rule_permissions(cards: &[Card]) -> String {
    emit_permissions(cards, &bind_cards(cards))
}

fn emit_sequences(out: &mut String) {
    out.push_str("#[allow(dead_code)]\npub(crate) mod sequence {\nuse crate::cards::CardId as Token;\nuse super::named::Frog;\n");
    out.push_str(include_str!("sequence_ops.rs"));
    out.push_str("
use self::{Actors::*, Actor::*, Audience::*, Damage::*, HandFilter::*, Relation::*, Side::*, StrikeGuard::*, Striker::*, Strikes::*, Ward::*, Op::*};
pub struct Program { pub replay: &'static str, pub ops: &'static [Op], pub draw: u8 }
pub static PROGRAMS: &[Program] = &[\n");
    assert!(SEQUENCES.len() <= 256);
    for (rule, plan) in SEQUENCES.iter().zip(crate::declarations::sequences::PLANS.iter()) {
        writeln!(out, "    Program {{ replay: {:?}, ops: &{:?}, draw: {} }},", rule.replay, plan.ops, plan.draw).unwrap();
    }
    out.push_str("];\n}\n");
}

fn damage_trap(card: &Card) -> Option<(&'static str, super::declarations::DamageTrap)> {
    if !card.has(crate::dsl::traits::Property::Trap) { return None; }
    bind_policy!(card, super::declarations::DAMAGE_TRAPS, super::declarations::DamageTrap)
}

fn emit_damage_traps(out: &mut String, cards: &[Card], slots: &[Slots]) {
    out.push_str("pub(crate) fn damage_traps() -> impl Iterator<Item=(usize,crate::effects::TrapAbility)> {\n    use crate::{cards::Thresholds, effects::{TrapAbility, TrapEffect, TrapDamage}};\n    [\n");
    for (id, card) in cards.iter().enumerate() {
        if let Some((_, rule)) = slots[id].damage_trap {
            writeln!(out, "        ({id}, {}), // {}", rule.emit(), card.name).unwrap();
        }
    }
    out.push_str("    ].into_iter()\n}\n");
}

// Keep declaration order in the generated table, even for renamed printings.
fn emit_indexed<K: std::fmt::Debug, T: Copy>(
    out: &mut String, cards: &[Card], slots: &[Slots], rules: &[(&str, K, T)],
    index: impl Fn(&Bound) -> Option<usize> + Copy, emit: impl Fn(T) -> String,
) {
    let bound = slots.iter().enumerate().flat_map(|(id, slot)| {
        slot.sources.iter().filter_map(move |(_, source)| index(source).map(|rule| (id, rule, rules[rule].2)))
    });
    emit_rows(out, cards, rules, bound, |op| format!("Some({})", emit(op)));
}

// Deck construction reads the copy allowance on this printing. A name
// shared in play (or a reference to another minion) conveys no permission.
fn unlimited_copies(card: &Card) -> bool {
    card.kind == "Minion" && !card.name.is_empty() && card.text.lines().any(|line| {
        let Some(subject) = line.strip_prefix("Your spellbook may include any number of ")
            .and_then(|s| s.strip_suffix('.')) else { return false };
        subject == card.name || subject.strip_suffix('s') == Some(&card.name)
    })
}

#[test]
fn spellbook_copy_limit_requires_its_own_allowance() {
    let mut card: Card = serde_json::from_value(serde_json::json!({
        "name": "Sea Wolves", "type": "Minion", "keywords": {},
        "text": "Your spellbook may include any number of Sea Wolves."
    })).unwrap();
    assert!(unlimited_copies(&card));
    card.name = "Other".into();
    assert!(!unlimited_copies(&card));
    card.text = "Counts as a Grey Wolves and has +1 power for each other Grey Wolves nearby.".into();
    assert!(!unlimited_copies(&card));
    card.text = "Airborne\nYour spellbook may include any number of Others.".into();
    assert!(unlimited_copies(&card));
    card.kind = "Avatar".into();
    assert!(!unlimited_copies(&card));
}

pub fn emit_permissions(cards: &[Card], slots: &[Slots]) -> String {
    let mut out = String::from("// Generated from reviewed ability permissions.\n");
    named_targets(cards, &mut out);
    delayed::emit(&mut out, slots);
    out.push_str(include_str!("departure_ops.rs"));
    out.push_str(include_str!("end_turn_ops.rs"));
    // Ruleset pieces are shared by multiple effects, including effects with no source card.
    for (name, kind, role) in [("Rubble", "Site", "RUBBLE_SITE"), ("Treasure", "Artifact", "TREASURE_TOKEN")] {
        let card = cards.iter().find(|c| c.name == name && c.kind == kind).expect("missing ruleset piece");
        assert!(token(card) || kind == "Site", "expected a token for {role}");
        writeln!(out, "pub(crate) const {role}: crate::cards::CardId = named::{name};").unwrap();
    }

    out.push_str("use crate::cards::CardId as OutputCard;\nuse named::{Skeleton, FootSoldier, Shoggoth, Hellhounds, HorribleHybrids};\n");
    emit_sequences(&mut out);
    allocations::emit(&mut out, cards, slots);
    targeted::emit(&mut out, cards, slots);
    magic::emit(&mut out, cards, slots);
    out.push_str("pub(crate) mod immediate {\nuse crate::cards::CardId as Form;\n");
    out.push_str(include_str!("immediate_ops.rs"));
    out.push_str("}\n");
    minion_rule::emit(&mut out, cards, slots);
    shot_rule::emit(&mut out, cards, slots);
    shot_trigger::emit(&mut out, cards, slots);
    out.push_str("pub(crate) mod selection {\n");
    out.push_str(include_str!("dsl/selection.rs"));
    out.push_str("}\n");
    prompted_genesis::emit(&mut out, cards, slots);
    entry_constraint::emit(&mut out, cards, slots);
    zone_plan::emit(&mut out, cards, slots);
    terrain_rule::emit(&mut out, cards, slots);
    battle_rule::emit(&mut out, cards, slots);
    permanent_rule::emit(&mut out, cards, slots);
    equipment_rule::emit(&mut out, cards, slots);
    encounter_rule::emit(&mut out, cards, slots);
    emit_damage_traps(&mut out, cards, slots);
    core_plans::emit(&mut out,cards);
    aim::emit(&mut out, cards, slots);
    payments::emit(&mut out,cards);
    borrowing::emit(&mut out, cards, slots);
    emit_resolutions(&mut out, cards, slots);
    out.push_str("impl crate::cards::CardId {\n");
    out.push_str("    pub(crate) fn attack_trigger(self, weaker: impl FnOnce() -> bool) -> Option<crate::combat::AttackTrigger> {\n        use crate::combat::AttackTrigger;\n        match self.0 {\n");
    for (id,c) in cards.iter().enumerate() {
        if let Some(count)=core_plans::attack_plunder(c) {
            writeln!(out,"            {id} => Some(AttackTrigger::Plunder({count})), // {}", c.name).unwrap();
        }
    }
    for (id, card) in cards.iter().enumerate() {
        if slots[id].strikes.iter().copied().any(|(_,rule)|rule == super::declarations::StrikePolicy::UntapAgainstWeaker) {
            writeln!(out, "            {id} => weaker().then_some(AttackTrigger::UntapAgainstWeaker), // {}",card.name).unwrap();
        }
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    // Dynamic grants provide one copy. Only printed multiplicities override it.
    out.push_str("    pub(crate) fn lance_grant(self) -> (Self, u8) {\n        let count = match self.0 {\n");
    for (id, card) in cards.iter().enumerate() {
        if card.kind == "Minion" && set(&card.keywords["lance"]) {
            let count = lance_count(&card.text);
            assert!(count > 0, "review Lance wording for {}", card.name);
            if count > 1 {
                writeln!(out, "            {id} => {count}, // {}", card.name).unwrap();
            }
        }
    }
    out.push_str("            _ => 1,\n        };\n        (named::Lance, count)\n    }\n");
    let fire_sites = ids(cards, |c| c.kind == "Site" && (element_mask(c) & 4 != 0
        || c.thresholds["fire"].as_u64().unwrap_or(0) > 0));
    assert!(!fire_sites.is_empty(), "missing fire sites");
    writeln!(out, "    pub(crate) fn fire_site_spell(self) -> Option<Self> {{\n        matches!(self.0, {fire_sites}).then_some(named::Fireball)\n    }}").unwrap();
    out.push_str("    pub(crate) fn directional_area(self) -> Option<&'static crate::catalog::damage_allocation::Area> {\n        use crate::catalog::damage_allocation::*;\n        use crate::generated_cards::{BEAST_MINION_TYPE, DRAGON_MINION_TYPE, MORTAL_MINION_TYPE, SPIRIT_MINION_TYPE};\n        match self.0 {\n");
    allocations::emit_areas(&mut out, cards, slots);
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn sequence(self) -> Option<crate::catalog::spell_sequences::ProgramId> {\n        use crate::catalog::spell_sequences::ProgramId;\n        match self.0 {\n");
    let mut found = vec![false; SEQUENCES.len()];
    for (id, slot) in slots.iter().enumerate() {
        for (_, source) in &slot.sources {
            if let Bound::Sequence(index) = source {
                found[*index] = true;
                writeln!(out, "            {id} => Some(ProgramId({index})), // {}", cards[id].name).unwrap();
            }
        }
    }
    for (rule, matched) in SEQUENCES.iter().zip(found) {
        assert!(matched, "review sequence {}", rule.text);
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn aura_behavior(self) -> Option<crate::turn::aura::Behavior> {\n        use crate::turn::aura::{Behavior, EndEffect::*, AfterEffect::*};\n        use crate::{aura_expiry::may_summon_from_hand, grid::Region::Surface, ongoing::{minions, units}};\n        match self.0 {\n");
    for (id, behavior, name) in printed_rows(cards, slots, "aura behavior", super::declarations::AURA_BEHAVIORS, |s| s.printed.aura) {
        writeln!(out, "            {id} => Some(Behavior::{behavior}), // {name}").unwrap();
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn site_aura_end_trigger(self) -> Option<crate::catalog::site_modifiers::AuraEndTrigger> {\n        use crate::catalog::site_modifiers::{AuraEndEffect, AuraEndTiming, AuraEndTrigger, AuraDamage::*, AuraMove::*};\n        match self.0 {\n");
    for (index, (_, _, _, expected)) in super::declarations::SITE_AURA_END_TRIGGERS.iter().enumerate() {
        let mut found = false;
        for (id, slot) in slots.iter().enumerate() {
            let Some(rule) = slot.site_aura_end.filter(|r| r.index == index) else { continue };
            let (timing, effect) = rule.op;
            writeln!(out, "            {id} => Some(AuraEndTrigger {{ timing: AuraEndTiming::{timing}, effect: AuraEndEffect::{effect} }}), // {}", cards[id].name).unwrap();
            found = true;
        }
        assert!(found, "review site aura end trigger {expected}");
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn single_site_placement(self) -> Option<crate::sites::rules::SingleSitePlacement> {\n        use crate::sites::rules::SingleSitePlacement;\n        match self.0 {\n");
    for (id, placement, name) in printed_rows(cards, slots, "single-site placement", super::declarations::SINGLE_SITE_PLACEMENTS, |s| s.printed.site_placement) {
        writeln!(out, "            {id} => Some(SingleSitePlacement::{placement}), // {name}").unwrap();
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn start_destroy_aura(self) -> Option<crate::sites::rules::StartDestroyAura> {\n        use crate::sites::rules::StartDestroyAura;\n        match self.0 {\n");
    for (id, kind, name) in printed_rows(cards, slots, "start destroy aura", super::declarations::START_DESTROY_AURAS, |s| s.printed.start_destroy) {
        writeln!(out, "            {id} => Some(StartDestroyAura::{kind}), // {name}").unwrap();
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    for (method, values) in [
        ("aura_summon_rule", printed_rows(cards, slots, "aura_summon_rule", super::declarations::AURA_SUMMON_RULES, |s| s.printed.aura_summon)),
        ("aura_field_rule", printed_rows(cards, slots, "aura_field_rule", super::declarations::AURA_FIELD_RULES, |s| s.printed.aura_field)),
    ] {
        out.push_str(&format!("    pub(crate) fn {method}(self) -> Option<crate::sites::rules::AuraFieldRule> {{\n        use crate::sites::rules::AuraFieldRule;\n        match self.0 {{\n"));
        for (id, rule, name) in values {
            writeln!(out, "            {id} => Some(AuraFieldRule::{rule}), // {name}").unwrap();
        }
        out.push_str("            _ => None,\n        }\n    }\n");
    }
    out.push_str("    pub(crate) fn site_static_rule(self) -> Option<crate::sites::rules::SiteStaticRule> {\n        use crate::sites::rules::SiteStaticRule;\n        match self.0 {\n");
    for (id, rule, name) in printed_rows(cards, slots, "site static rule", super::declarations::SITE_STATIC_RULES, |s| s.printed.site_static) {
        writeln!(out, "            {id} => Some(SiteStaticRule::{rule}), // {name}").unwrap();
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn site_genesis_rule(self) -> Option<crate::sites::rules::SiteGenesisRule> {\n        use crate::sites::rules::SiteGenesisRule;\n        match self.0 {\n");
    for (id, rule, name) in printed_rows(cards, slots, "site genesis rule", super::declarations::SITE_GENESIS_RULES, |s| s.printed.site_genesis) {
        writeln!(out, "            {id} => Some(SiteGenesisRule::{rule}), // {name}").unwrap();
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn water_aura_rule(self) -> Option<crate::sites::rules::WaterAuraRule> {\n        use crate::sites::rules::WaterAuraRule;\n        match self.0 {\n");
    for (id, rule, name) in printed_rows(cards, slots, "water aura rule", super::declarations::WATER_AURA_RULES, |s| s.printed.water_aura) {
        writeln!(out, "            {id} => Some(WaterAuraRule::{rule}), // {name}").unwrap();
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn site_board_rule(self) -> Option<crate::sites::rules::SiteBoardRule> {\n        use crate::sites::rules::SiteBoardRule;\n        match self.0 {\n");
    for (id, rule, name) in printed_rows(cards, slots, "site board rule", super::declarations::SITE_BOARD_RULES, |s| s.printed.site_board) {
        writeln!(out, "            {id} => Some(SiteBoardRule::{rule}), // {name}").unwrap();
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn site_activation(self) -> Option<crate::sites::rules::SiteActivation> {\n        use crate::sites::rules::{SiteActivation, SiteActivationEffect};\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::SITE_ACTIVATION_RULES, |s| s.printed.site_activation, |op| op.to_string());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn site_modifier(self) -> Option<crate::sites::rules::SiteModifier> {\n        use crate::cards::Element;\n        use crate::sites::rules::{SiteDrawback, SiteModifier};\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::SITE_MODIFIER_RULES, |s| s.printed.site_modifier, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn site_modifier_genesis(self) -> Option<crate::sites::rules::SiteModifierGenesis> {\n        use crate::sites::rules::{NearbySiteEffect, SiteModifierGenesis};\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::SITE_MODIFIER_GENESIS_RULES, |s| s.printed.site_modifier_genesis, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn site_trigger(self) -> Option<crate::sites::rules::SiteTrigger> {\n        use crate::sites::rules::SiteTrigger;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::SITE_TRIGGER_RULES, |s| s.printed.site_trigger, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn site_trigger_genesis(self) -> Option<crate::sites::rules::SiteTriggerGenesis> {\n        use crate::sites::rules::SiteTriggerGenesis;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::SITE_TRIGGER_GENESIS_RULES, |s| s.printed.site_trigger_genesis, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn artifact_ability(self) -> Option<crate::sites::rules::ArtifactAbility> {\n        use crate::sites::rules::ArtifactAbility;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::ARTIFACT_RULES, |s| s.printed.artifact, |op| op.emit());
    for (id, card) in cards.iter().enumerate() {
        if let Some((_, bonus)) = &slots[id].bearer_movement {
            writeln!(out, "            {id} => Some(ArtifactAbility::BearerMovementBonus {{ bonus: {bonus} }}),").unwrap();
        } else if card.kind == "Artifact" && card.text.lines().any(|line| line.trim().starts_with("Bearer has Movement +")) {
            panic!("review bearer movement for {}", card.name);
        }
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn minion_deathrite(self) -> Option<crate::sites::rules::MinionDeathrite> {\n        use crate::sites::rules::MinionDeathrite;\n        match self.0 {\n");
    for &(kind, printed, _) in super::declarations::MINION_DEATHRITE_RULES {
        assert!(cards.iter().any(|c| c.kind == kind && c.text == printed), "review minion deathrite {printed}");
    }
    for (id, card) in cards.iter().enumerate() {
        if let Some((_, spec)) = &slots[id].minion_deathrite {
            writeln!(out, "            {id} => Some({}), // {}", spec.emit(), card.name).unwrap();
        }
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn movement_rules(self) -> &'static [crate::movement::MovementRule] {\n        use crate::movement::{Displacement::*, MovementRule::*};\n        match self.0 {\n");
    let mut movement_used = vec![false; super::declarations::MOVEMENT_RULES.len()];
    for (id, slot) in slots.iter().enumerate() {
        if slot.movement.is_empty() { continue; }
        let rules = slot.movement.iter().map(|rule| {
            movement_used[rule.index] = true;
            rule.op.to_string()
        }).collect::<Vec<_>>().join(", ");
        writeln!(out, "            {id} => &[{rules}], // {}", cards[id].name).unwrap();
    }
    for ((_, _, rule), used) in super::declarations::MOVEMENT_RULES.iter().zip(movement_used) {
        assert!(used, "review clause {rule}");
    }
    out.push_str("            _ => &[],\n        }\n    }\n");
    out.push_str("    pub(crate) fn conditional_keywords(self) -> &'static [(crate::catalog::minion_modifiers::KeywordCondition, u32)] {\n        use crate::catalog::minion_modifiers::KeywordCondition::*;\n        use crate::cards::Keywords;\n        match self.0 {\n");
    for &(text, condition, keyword) in CONDITIONAL_KEYWORDS {
        assert!(slots.iter().any(|slot| slot.sources.iter().any(|(_, b)| *b == Bound::When(condition, keyword))),
            "review clause {text}");
    }
    for (id, slot) in slots.iter().enumerate() {
        let rules: Vec<_> = slot.sources.iter().filter_map(|(_, binding)| {
            let Bound::When(condition, keyword) = binding else { return None };
            let mask = format!("{keyword:?}").to_uppercase();
            Some(format!("({condition:?}, Keywords::{mask})"))
        }).collect();
        if !rules.is_empty() {
            writeln!(out, "            {id} => &[{}], // {}", rules.join(", "), cards[id].name).unwrap();
        }
    }
    out.push_str("            _ => &[],\n        }\n    }\n");
    out.push_str("    pub(crate) fn entry_copy_rule(self) -> Option<crate::ecs::identity::CopySource> {\n        use crate::ecs::identity::CopySource;\n        match self.0 {\n");
    for &(_, _, requirement) in super::declarations::ENTRY_COPY_RULES {
        let mut found = false;
        for (id, slot) in slots.iter().enumerate() {
            if slot.sources.iter().any(|(_, b)| *b == Bound::Copy(requirement)) {
                let name = &cards[id].name;
                writeln!(out, "            {id} => Some(CopySource::{requirement:?}), // {name}").unwrap();
                found = true;
            }
        }
        assert!(found, "review entry copy source {requirement:?}");
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn zero_unless_adjacent(self) -> Option<crate::catalog::minion_modifiers::AdjacentAlly> {\n        use crate::catalog::minion_modifiers::AdjacentAlly;\n        match self.0 {\n");
    for &(text, rule) in ZERO_UNLESS_ADJACENT {
        let mut found = false;
        for (id, slot) in slots.iter().enumerate() {
            if slot.sources.iter().any(|(_, b)| *b == Bound::Require(rule)) {
                found = true;
                writeln!(out, "            {id} => Some(AdjacentAlly::{rule:?}), // {}", cards[id].name).unwrap();
            }
        }
        assert!(found, "review adjacent power requirement {rule:?} {text}");
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn minion_passive(self) -> Option<crate::sites::rules::MinionPassive> {\n        use crate::sites::rules::MinionPassive;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::MINION_PASSIVE_RULES, |s| s.printed.minion_passive, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    let knights = ids(cards, |card| card.name.split(|c: char| !c.is_alphanumeric())
        .any(|word| matches!(word, "Knight" | "Knights" | "Sir" | "Dame")));
    let rivers = ids(cards, |card| card.kind == "Site" && card.name.contains("River"));
    assert!(!knights.is_empty() && !rivers.is_empty(), "missing printed name groups");
    writeln!(out, "    pub(crate) fn is_knight_sir_or_dame(self) -> bool {{ matches!(self.0, {knights}) }}").unwrap();
    writeln!(out, "    pub(crate) fn has_river_name(self) -> bool {{ matches!(self.0, {rivers}) }}").unwrap();
    // A site that adds Genesis to a Deathrite cannot add a second copy of
    // an ability that already fires at both checkpoints.
    let combined = cards.iter().zip(slots).enumerate().filter_map(|(id, (card, slot))| {
        let shared = crate::routes::shared_genesis(card) || slot.sources.iter().any(|(_, bound)| {
            matches!(bound, Bound::Resolution(index) if DEFINITIONS[*index].1.repeated_trigger().is_some())
        });
        assert_eq!(shared, card.text.lines().any(|s| s.starts_with("Genesis & Deathrite →")),
            "review combined trigger on {}", card.name);
        shared.then(|| id.to_string())
    }).collect::<Vec<_>>().join(" | ");
    writeln!(out, "    pub(crate) fn has_combined_genesis_deathrite(self) -> bool {{ matches!(self.0, {combined}) }}").unwrap();
    let genesis = ids(cards, has_standalone_genesis);
    assert!(!genesis.is_empty(), "missing standalone Genesis abilities");
    writeln!(out, "    pub(crate) fn has_standalone_genesis(self) -> bool {{ matches!(self.0, {genesis}) }}").unwrap();
    out.push_str("    pub(crate) fn unit_genesis(self) -> Option<crate::summon::unit_genesis::UnitGenesis> {\n        use crate::summon::unit_genesis::{UnitArea, UnitFilter, UnitGenesis};\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::UNIT_GENESIS_RULES, |s| s.printed.unit_genesis, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn unit_activated(self) -> Option<crate::hooks::minions::activated::UnitActivatedSpec> {\n        use crate::hooks::minions::activated::{UnitActivated, UnitActivatedSpec};\n        match self.0 {\n");
    emit_indexed(&mut out, cards, slots, UNIT_ACTIVATED_RULES, |bound| match bound {
        Bound::UnitActivated(id) => Some(*id),
        _ => None,
    }, |spec| spec.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn unit_rule_ability(self) -> Option<crate::hooks::units_artifacts::UnitRuleAbilitySpec> {\n        use crate::hooks::units_artifacts::{TargetRange, UnitRuleAbility, UnitRuleAbilitySpec};\n        match self.0 {\n");
    emit_indexed(&mut out, cards, slots, UNIT_RULE_ABILITIES, |bound| match bound {
        Bound::UnitAbility(id) => Some(*id),
        _ => None,
    }, |spec| spec.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn unit_rule_deathrite(self) -> Option<crate::hooks::units_artifacts::UnitRuleDeathrite> {\n        use crate::hooks::units_artifacts::UnitRuleDeathrite;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::UNIT_RULE_DEATHRITES, |s| s.printed.unit_rule_deathrite, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn hook_deathrite(self) -> Option<crate::hooks::minions::deathrite::HookDeathrite> {\n        use crate::hooks::minions::deathrite::HookDeathrite;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::HOOK_DEATHRITE_RULES, |s| s.printed.hook_deathrite, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn hook_end_of_turn(self) -> Option<HookEndOfTurn> {\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::HOOK_END_OF_TURN_RULES, |s| s.printed.hook_end_of_turn, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn combat_rule(self) -> Option<crate::catalog::minion_combat::CombatRule> {\n        use crate::catalog::minion_combat::CombatRule;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::COMBAT_RULES, |s| s.printed.combat, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn permanent_static_rule(self) -> Option<crate::catalog::artifacts_avatars::PermanentStaticRule> {\n        use crate::catalog::artifacts_avatars::{EntryBlockFilter, PermanentStaticRule};\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::PERMANENT_STATIC_RULES, |s| s.printed.permanent_static, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn site_aura_static_rule(self) -> Option<crate::catalog::sites_auras::SiteAuraStaticRule> {\n        use crate::catalog::sites_auras::SiteAuraStaticRule;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::SITE_AURA_STATIC_RULES, |s| s.printed.site_aura_static, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn sentinel_trap_damage(self) -> Option<i16> {\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::SENTINEL_TRAP_RULES, |s| s.printed.sentinel_trap, |op| op.to_string());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn minion_entry_rule(self) -> Option<crate::catalog::minion_entry::MinionEntryRule> {\n        use crate::catalog::minion_entry::MinionEntryRule;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::MINION_ENTRY_RULES, |s| s.printed.minion_entry, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn minion_trigger_rule(self) -> Option<crate::catalog::minion_triggers::MinionTriggerRule> {\n        use crate::catalog::minion_triggers::MinionTriggerRule;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::MINION_TRIGGER_RULES, |s| s.printed.minion_trigger, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn unit_projectile_rule(self) -> Option<crate::catalog::unit_projectiles::UnitProjectileRule> {\n        use crate::catalog::unit_projectiles::UnitProjectileRule;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::UNIT_PROJECTILE_RULES, |s| s.printed.unit_projectile, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn turn_choice_rule(self) -> Option<crate::catalog::minion_turn_choices::TurnChoiceRule> {\n        use crate::catalog::minion_turn_choices::TurnChoiceRule;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::TURN_CHOICE_RULES, |s| s.printed.turn_choice, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn genesis_zone_rule(self) -> Option<crate::catalog::genesis_zones::GenesisZoneRule> {\n        use crate::catalog::genesis_zones::GenesisZoneRule;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::GENESIS_ZONE_RULES, |s| s.printed.genesis_zone, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn search_rule(self) -> Option<crate::search::SearchRule> {\n        use crate::search::SearchRule;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::SEARCH_RULES, |s| s.printed.search, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn end_turn_policy(self) -> Option<crate::turn::end::EndTurnPolicy> {\n        use crate::turn::end::EndTurnPolicy;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::END_TURN_POLICY_RULES, |s| s.printed.end_turn, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn start_turn_policy(self) -> Option<crate::turn::start::StartTurnPolicy> {\n        use crate::turn::start::StartTurnPolicy;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::START_TURN_POLICY_RULES, |s| s.printed.start_turn, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn carried_by_beast(self) -> bool {\n        matches!(self.0,\n");
    let mut emitted_beast = BTreeSet::new();
    for &(kind, printed) in super::declarations::CARRIED_BY_BEAST_RULES {
        let mut found = false;
        for (id, card) in cards.iter().enumerate() {
            if card.kind == kind && card.text.lines().any(|l| l == printed) {
                found = true;
                emitted_beast.insert(id);
            }
        }
        assert!(found, "review carried by beast rule {printed}");
    }
    let beast_ids: Vec<String> = emitted_beast.into_iter().map(|id| id.to_string()).collect();
    writeln!(out, "            {}", beast_ids.join(" | ")).unwrap();
    out.push_str("        )\n    }\n");
    out.push_str("    pub(crate) fn kill_trigger_policy(self) -> Option<crate::catalog::warp::KillTriggerPolicy> {\n        use crate::catalog::warp::KillTriggerPolicy;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::KILL_TRIGGER_POLICY_RULES, |s| s.printed.kill_trigger_policy, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn immediate_magic_rule(self) -> Option<crate::catalog::immediate_magic::ImmediateMagicRule> {\n        use crate::catalog::immediate_magic::ImmediateMagicRule;\n        match self.0 {\n");
    emit_indexed(&mut out, cards, slots, IMMEDIATE_MAGIC_RULES, |bound| match bound {
        Bound::Immediate(id) => Some(*id),
        _ => None,
    }, |spec| spec.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn deck_look_rule(self) -> Option<crate::sites::river_genesis::OrderRule> {\n        use crate::sites::river_genesis::OrderRule;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::DECK_LOOK_RULES, |s| s.printed.deck_look, |op| format!("OrderRule::{op}"));
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn water_flood_rule(self) -> Option<crate::catalog::water_avatar::WaterFloodRule> {\n        use crate::catalog::water_avatar::WaterFloodRule;\n        match self.0 {\n");
    for (id, rule, name) in printed_rows(cards, slots, "water flood rule", super::declarations::WATER_FLOOD_RULES, |s| s.printed.water_flood) {
        writeln!(out, "            {id} => Some({rule}), // {name}").unwrap();
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn egg_rule(self) -> Option<crate::artifact_life::Egg> {\n        use crate::artifact_life::Egg;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::EGG_RULES, |s| s.printed.egg, |life_delta| format!("Egg {{ life_delta: {life_delta} }}"));
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn death_life_rule(self) -> Option<crate::artifact_life::DeathLifeRule> {\n        use crate::artifact_life::DeathLifeRule;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::DEATH_LIFE_RULES, |s| s.printed.death_life, |op| op.to_string());
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn unit_transport_ongoing(self) -> Option<crate::ecs::attachment::UnitTransport> {\n        use crate::ecs::attachment::UnitTransport;\n        match self.0 {\n");
    for (id, kind, name) in printed_rows(cards, slots, "ongoing unit transport", super::declarations::UNIT_TRANSPORT_ONGOING, |s| s.printed.transport_ongoing) {
        writeln!(out, "            {id} => Some(UnitTransport::{kind}), // {name}").unwrap();
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn unit_transport(self) -> Option<crate::ecs::attachment::UnitTransport> {\n        use crate::ecs::attachment::UnitTransport;\n        match self.0 {\n");
    for (id,c) in cards.iter().enumerate(){
        if let Some(core_plans::Special::PickupAdjacentEnemies{weaker_only,disable})=core_plans::special(c){
            writeln!(out,"            {id} => Some(UnitTransport::AdjacentEnemies {{ weaker_only: {weaker_only}, disable: {disable} }}), // {}",c.name).unwrap();
        }
    }
    emit_printed(&mut out, cards, slots, super::declarations::UNIT_TRANSPORTS, |s| s.printed.unit_transport, |op| format!("UnitTransport::{op}"));
    out.push_str("            _ => None,\n        }\n    }\n");
    for (method, values) in [
        ("casts_top_dragon_discount", printed_rows(cards, slots, "cradle artifact", super::declarations::CRADLE_ARTIFACTS, |s| s.printed.cradle)),
        ("recasts_banished_dead_minion", printed_rows(cards, slots, "deathspeaker avatar", super::declarations::DEATHSPEAKER_AVATARS, |s| s.printed.deathspeaker)),
        ("extends_surface_range", printed_rows(cards, slots, "surface range site", super::declarations::SURFACE_RANGE_SITES, |s| s.printed.surface_range)),
    ] {
        writeln!(out, "    pub(crate) fn {method}(self) -> bool {{\n        match self.0 {{").unwrap();
        for (id, val, name) in values {
            writeln!(out, "            {id} => {val}, // {name}").unwrap();
        }
        out.push_str("            _ => false,\n        }\n    }\n");
    }
    out.push_str("    pub(crate) fn steps_after_ranged_strike(self) -> bool {\n        match self.0 {\n");
    for (id, card) in cards.iter().enumerate() {
        if slots[id].strikes.iter().copied().any(|(_,rule)|rule == super::declarations::StrikePolicy::MayStepAfterRanged) {
            writeln!(out, "            {id} => true, // {}",card.name).unwrap();
        }
    }
    out.push_str("            _ => false,\n        }\n    }\n");
    out.push_str("    pub(crate) fn allies_wrap_vertical(self) -> bool {\n        match self.0 {\n");
    let mut wrap_found = false;
    for (id, card) in cards.iter().enumerate() {
        if card.kind == "Minion" && card.clause(super::declarations::VERTICAL_WRAP_CLAUSE) {
            writeln!(out, "            {id} => true, // {}", card.name).unwrap();
            wrap_found = true;
        }
    }
    assert!(wrap_found, "review vertical wrap clause");
    out.push_str("            _ => false,\n        }\n    }\n");
    out.push_str("    pub(crate) fn avatar_site_action(self) -> Option<crate::sites::play::AvatarSiteAction> {\n        use crate::sites::play::AvatarSiteAction;\n        match self.0 {\n");
    for (id, slot) in slots.iter().enumerate() {
        let card = &cards[id];
        if let Some(draw) = core_plans::site_action(card).or_else(|| slot.sources.iter().any(|(_, b)| *b == Bound::TapSite).then_some(true)) {
            writeln!(out, "            {id} => Some(AvatarSiteAction {{ play_from_hand: true, draw_from_atlas: {draw} }}), // {}", card.name).unwrap();
        }
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    out.push_str("    pub(crate) fn marked_cast_policy(self) -> Option<crate::casting::minion::MarkedCastPolicy> {\n        use crate::casting::minion::MarkedCastPolicy;\n        match self.0 {\n");
    let mut found = false;
    for (id, slot) in slots.iter().enumerate() {
        for (_, b) in &slot.sources {
            if let Bound::MarkedCast(setup_squares, discount) = *b {
                writeln!(out, "            {id} => Some(MarkedCastPolicy {{ setup_squares: {setup_squares}, discount: {discount} }}), // {}", cards[id].name).unwrap();
                found = true;
            }
        }
    }
    assert!(found, "review marked cast");
    out.push_str("            _ => None,\n        }\n    }\n");
    for (text, rules) in MINION_CAST {
        assert!(slots.iter().any(|s| s.sources.iter().any(|(_, b)| *b == Bound::Cast(rules.as_slice()))),
            "review missing cast instruction {text}");
    }
    emit_cast_rules(cards, slots, &mut out);
    out.push_str("    pub(crate) fn death_preventions(self) -> u8 {\n        match self.0 {\n");
    for (id, slot) in slots.iter().enumerate() {
        if let Some(limit) = slot.preventions {
            writeln!(out, "            {id} => {limit}, // {}", cards[id].name).unwrap();
        }
    }
    out.push_str("            _ => 0,\n        }\n    }\n");
    for rule in [RandomRule::AllByBearerController, RandomRule::OpposingByUnitController] {
        let method = rule.method();
        writeln!(out, "    pub(crate) fn {method}(self) -> bool {{\n        match self.0 {{").unwrap();
        let mut found = false;
        for (id, slot) in slots.iter().enumerate() {
            if slot.random == Some(rule) {
                writeln!(out, "            {id} => true, // {}", cards[id].name).unwrap();
                found = true;
            }
        }
        assert!(found, "missing {rule:?}");
        out.push_str("            _ => false,\n        }\n    }\n");
    }
    out.push_str("    pub(crate) fn equipment_ranged_range(self) -> u8 {\n        match self.0 {\n");
    emit_rows(&mut out, cards, super::declarations::EQUIPMENT_RANGED_RANGE, printed_bindings(slots, |s| s.printed.equipment_range), |op| op.to_string());
    out.push_str("            _ => 0,\n        }\n    }\n");
    out.push_str("    pub(crate) fn omphalos_elements(self) -> u8 {\n        use crate::cards::Elements;\n        match self.0 {\n");
    emit_rows(&mut out, cards, super::declarations::OMPHALOS_ELEMENTS, printed_bindings(slots, |s| s.printed.omphalos), |op| op.to_string());
    out.push_str("            _ => 0,\n        }\n    }\n");
    out.push_str("    pub(crate) fn minion_condition(self) -> Option<crate::sites::rules::MinionCondition> {\n        use crate::sites::rules::MinionCondition;\n        match self.0 {\n");
    emit_printed(&mut out, cards, slots, super::declarations::MINION_CONDITION_RULES, |s| s.printed.minion_condition, |op| op.emit());
    out.push_str("            _ => None,\n        }\n    }\n");
    artifact_activations(cards, slots, &mut out);
    site_transforms(cards, slots, &mut out);
    out.push_str("    pub(crate) fn site_income(self) -> crate::sites::rules::SiteIncome {\n        use crate::sites::rules::SiteIncome;\n        match self.0 {\n");
    for &(condition, clause) in SITE_INCOME_RULES {
        let group = ids(slots, |s| s.site_income == Some((condition, clause)));
        assert!(!group.is_empty(), "review changed site income: {condition:?}");
        writeln!(out, "            {group} => SiteIncome::{condition:?},").unwrap();
    }
    out.push_str("            _ => SiteIncome::Standard,\n        }\n    }\n");
    let seasonal = ids(cards, |c| c.kind == "Site" && c.clause(SEASONAL_RIVER_CLAUSE));
    assert!(!seasonal.is_empty(), "review changed seasonal river genesis");
    writeln!(out, "    pub(crate) fn is_seasonal_river(self) -> bool {{ matches!(self.0, {seasonal}) }}").unwrap();
    for (index, &(name, _, method)) in super::declarations::AVATAR_RULES.iter().enumerate() {
        let group = ids(slots, |s| s.printed.deck.is_some_and(|r| r.index == index));
        assert!(!group.is_empty(), "review changed avatar rule for {name}");
        writeln!(out,"    pub fn {method}(self) -> bool {{ matches!(self.0, {group}) }}").unwrap();
    }
    // Check the reviewed source separately from applying the permission.
    for &(name, clause) in super::declarations::UNLIMITED_SPELLS {
        assert!(cards.iter().any(|c| c.name == name && c.clause(clause) && unlimited_copies(c)),
            "review changed spellbook allowance for {name}");
    }
    let group = ids(cards, unlimited_copies);
    writeln!(out, "    pub(crate) fn unlimited_spellbook_copies(self) -> bool {{ matches!(self.0, {group}) }}").unwrap();
    for &(symbol, kind, name, clause) in super::declarations::CHECKED_EFFECT_SOURCES {
        let mut matches = cards.iter().filter(|c| c.kind == kind && c.clause(clause));
        let card = matches.next().unwrap_or_else(|| panic!("review changed effect for {name}"));
        assert_eq!(card.name, name, "review effect attribution for {symbol}");
        assert!(matches.next().is_none(), "review additional source of {symbol}");
    }
    for &(method, kind, name) in super::declarations::CARD_ROLES {
        let group = ids(cards, |c| c.kind == kind && c.name == name);
        assert!(!group.is_empty(), "review changed role for {name}");
        writeln!(out, "    pub(crate) fn {method}(self) -> bool {{ matches!(self.0, {group}) }}").unwrap();
    }
    for (index, &(_, _, method)) in super::declarations::PRINTED_RULES.iter().enumerate() {
        let group = ids(slots, |s| s.printed.permission.is_some_and(|r| r.index == index));
        assert!(!group.is_empty(), "review changed printed rule for {method}");
        writeln!(out, "    pub(crate) fn {method}(self) -> bool {{ matches!(self.0, {group}) }}").unwrap();
    }
    for (index, &(_, name, _, method)) in super::declarations::RULE_PERMISSIONS.iter().enumerate() {
        let group = ids(slots, |s| s.printed.named_permission.is_some_and(|r| r.index == index));
        assert!(!group.is_empty(), "review changed rule for {name}");
        writeln!(out,"    pub(crate) fn {method}(self) -> bool {{ matches!(self.0, {group}) }}").unwrap();
    }
    use super::declarations::BEARS;
    let minion = |name: &str| {
        cards.iter().position(|c| c.kind == "Minion" && c.name == name)
            .unwrap_or_else(|| panic!("missing minion {name}"))
    };
    collection_rules(cards, slots, &mut out);
    let alpha_beast = |card: &Card| {
        card.kind == "Minion" && !token(card) && card.subtype("Beast")
            && card.sets.iter().any(|set| set == "Alpha")
    };
    let pool = cards.iter().enumerate().filter(|(_, c)| alpha_beast(c))
        .map(|(id, _)| format!("crate::cards::CardId({id})")).collect::<Vec<_>>();
    assert!(!pool.is_empty(), "missing Alpha Beasts");
    writeln!(out, "    pub(crate) const ALPHA_BEASTS: &'static [Self] = &[{}];", pool.join(", ")).unwrap();
    out.push_str("    pub(crate) fn alpha_printing(self) -> Option<AlphaPrinting> {\n        match self.0 {\n");
    for &(name, cost, power) in super::declarations::ALPHA_BEAST_PRINTINGS {
        let id = minion(name);
        let face = &cards[id];
        assert!(alpha_beast(face) && face.attack == face.defence, "review Alpha printing for {name}");
        let power_delta = i8::try_from(i16::from(power) - i16::from(face.attack.expect("printed power"))).expect("Alpha power adjustment");
        writeln!(out, "            {id} => Some(AlphaPrinting {{ cost: {cost}, power_delta: {power_delta} }}), // {name}").unwrap();
    }
    out.push_str("            _ => None,\n        }\n    }\n");
    let bears = BEARS.iter().map(|name| minion(name).to_string()).collect::<Vec<_>>().join(" | ");
    writeln!(out, "    pub(crate) fn is_bear(self) -> bool {{ matches!(self.0, {bears}) }}").unwrap();
    out.push_str("    pub(crate) fn is_cemetery_bear(self) -> bool { self.is_bear() || matches!(self.special_action(),Some(SpecialAction::TransformMortalOrBearFromHand{..})) }\n");
    let targeted = ids(cards, |c| c.text.lines().any(|line| line.split_once('→')
        .is_some_and(|(_, effect)| effect.split_whitespace().any(|w| w.eq_ignore_ascii_case("target")))));
    writeln!(out, "    pub(crate) fn has_targeted_ability(self) -> bool {{ matches!(self.0, {targeted}) }}").unwrap();
    out.push_str("}\n");
    out.push_str("\npub(crate) struct AlphaPrinting {\n    pub cost: u8,\n    pub power_delta: i8,\n}\n");
    for (index, (phase, _)) in REVEAL_PHASES.into_iter().enumerate() {
        writeln!(out, "
impl crate::cards::CardId {{
    pub const fn {phase}_reveal(self) -> Option<crate::reveal::RevealTop> {{
        use crate::reveal::*;
        match self.0 {{").unwrap();
        let mut found = false;
        for (id, slot) in slots.iter().enumerate() {
            let Some(reveal) = &slot.reveals[index] else { continue };
            let rule = emit_reveal(reveal);
            writeln!(out, "            {id} => Some({rule}),").unwrap();
            found = true;
        }
        assert!(found, "missing {phase} spellbook reveals");
        out.push_str("            _ => None,\n        }\n    }\n}\n");
    }
    fn printed_rules<T: Copy + std::fmt::Display>(
        out: &mut String, cards: &[Card], ty: &str, method: &str,
        rules: &[(&str, &str, T)], slots: &[Slots], get: impl Fn(&Slots) -> Option<PrintedRule<T>>,
    ) {
        writeln!(out, "\n#[derive(Clone, Copy, Debug, PartialEq, Eq)]\npub(crate) enum {ty} {{").unwrap();
        let mut variants = BTreeSet::new();
        for (_, _, effect) in rules {
            if variants.insert(effect.to_string()) {
                writeln!(out, "    {effect},").unwrap();
            }
        }
        writeln!(out, "}}\nimpl crate::cards::CardId {{\n    pub(crate) fn {method}(self) -> Option<{ty}> {{\n        Some(match self.0 {{").unwrap();
        for (id, effect, name) in printed_rows(cards, slots, ty, rules, get) {
            writeln!(out, "            {id} => {ty}::{effect}, // {name}").unwrap();
        }
        out.push_str("            _ => return None,\n        })\n    }\n}\n");
    }
    printed_rules(&mut out, cards, "SitePlacement", "placement", super::declarations::SITE_PLACEMENTS, slots, |s| s.printed.placement);
    printed_rules(&mut out, cards, "WallRule", "wall_rule", super::declarations::WALL_RULES, slots, |s| s.printed.wall);
    out
}

pub fn artifact_subtypes(cards: &[Card]) -> String {
    let instruments = ids(cards, |c| c.kind == "Artifact" && c.subtype("Instruments"));
    let documents = ids(cards, |c| c.kind == "Artifact" && c.subtype("Document"));
    let weapons_or_armor = ids(cards, |c| {
        c.kind == "Artifact" && (c.subtype("Weapon") || c.subtype("Armor"))
    });
    assert!(
        !instruments.is_empty() && !documents.is_empty() && !weapons_or_armor.is_empty(),
        "missing artifact subtype data"
    );
    format!(
        "// Generated from upstream artifact subtypes.\nimpl crate::cards::CardId {{\n    pub(crate) fn is_instrument(self) -> bool {{\n        matches!(self.0, {instruments})\n    }}\n    pub fn is_document(self) -> bool {{\n        matches!(self.0, {documents})\n    }}\n    pub fn is_weapon_or_armor(self) -> bool {{\n        matches!(self.0, {weapons_or_armor})\n    }}\n}}\n"
    )
}

#[path = "layers.rs"]
mod layers;

fn continuous_properties(out: &mut String, cards: &[Card], slots: &[Slots]) {
    let royalty = ids(cards, |c| c.name.split(|ch: char| !ch.is_alphanumeric())
        .any(|word| matches!(word, "King" | "Queen" | "Queene" | "Prince" | "Princess")));
    writeln!(out, "\nimpl CardId {{\n    pub(crate) fn is_royalty(self) -> bool {{ matches!(self.0, {royalty}) }}").unwrap();
    use crate::declarations::{ArtifactAbilitySpec, MinionConditionSpec, MinionPassiveSpec};
    use crate::dsl::printed::NamedPermission;
    use core_plans::ops::BodyShape;
    use entry_constraint::ops::EntryConstraint;

    // Emit printed characteristics from the bound rules. The runtime layer
    // decides separately which characteristics survive silence or disablement.
    for (property, group) in [
        ("resists_deed", ids(slots, |s| {
            s.printed.named_permission.is_some_and(|r| r.op == NamedPermission::ImmutableSite)
        })),
        ("supplies_water_while_active", ids(cards, |c| {
            c.kind == "Site" && c.text.lines().any(|line| line.split_whitespace().next() == Some("Flooded."))
        })),
        ("animates_as_flying_automaton", ids(slots, |s| {
            s.printed.artifact.is_some_and(|r| r.op == ArtifactAbilitySpec::AnimateOnOpponentTurn)
        })),
        ("innate_spellcaster", ids(slots, |s| {
            s.printed.artifact.is_some_and(|r| r.op == ArtifactAbilitySpec::NonFireSpellcaster)
        })),
        ("requires_disable_check", ids(slots, |s| {
            s.printed.minion_condition.is_some_and(|r| r.op == MinionConditionSpec::DisabledUntilNearbyMortalOrBeastDies)
                || s.printed.minion_passive.is_some_and(|r| r.op == MinionPassiveSpec::DisableAdjacentRestingMinions)
                || matches!(s.entry_constraint, Some((_, EntryConstraint::Outerbound)))
        })),
        ("intrinsic_voidwalk", ids(cards, |c| {
            matches!(core_plans::bind(c, core_plans::BODY_SHAPE), Some((_, _, _, BodyShape::OuterRing)))
        })),
    ] {
        assert!(!group.is_empty(), "missing continuous property {property}");
        writeln!(out, "    pub(crate) fn {property}(self) -> bool {{ matches!(self.0, {group}) }}").unwrap();
    }
    out.push_str("}\n");
}

#[test]
fn continuous_properties_follow_the_printed_rules() {
    use crate::dsl::book::*;
    let card = |kind: &str, name: &str, text: &str| -> Card {
        serde_json::from_value(serde_json::json!({
            "name": name, "type": kind, "text": text, "keywords": {}
        })).unwrap()
    };
    let cards = [
        card("Site", Bedrock::NAME, Bedrock::TEXT),
        card("Site", "New marsh", "Flooded. A different instruction."),
        card("Artifact", "New guardian", TombstoneWardens::TEXT),
        card("Artifact", "New caster", WickerManikin::TEXT),
        card("Minion", "New sleeper", HollowOne::TEXT),
        card("Minion", "New gorgon", StoneGazeGorgons::TEXT),
        card("Minion", "New yeti", AYetiSoShy::TEXT),
        card("Minion", "New serpent", Jormungand::TEXT),
        card("Site", Bedrock::NAME, "Ward"),
        card("Site", MismanagedMortuary::NAME, "Treat your opponent's cemetery as yours, and vice versa."),
        card("Minion", "Not a site", "Flooded."),
        card("Artifact", WickerManikin::NAME, TombstoneWardens::TEXT),
        card("Minion", Jormungand::NAME, "Stealth"),
    ];
    let mut out = String::new();
    continuous_properties(&mut out, &cards, &bind_cards(&cards));
    for (method, ids) in [
        ("resists_deed", "0"),
        ("supplies_water_while_active", "1"),
        ("animates_as_flying_automaton", "2 | 11"),
        ("innate_spellcaster", "3"),
        ("requires_disable_check", "4 | 5 | 6"),
        ("intrinsic_voidwalk", "7"),
    ] {
        assert!(out.contains(&format!("fn {method}(self) -> bool {{ matches!(self.0, {ids}) }}")), "{method}");
    }
}

#[cfg(test)]
pub fn cards(cards: &[Card], index: &HashMap<&str, usize>) -> String {
    emit_cards(cards, index, &bind_cards(cards))
}

pub fn emit_cards(cards: &[Card], index: &HashMap<&str, usize>, slots: &[Slots]) -> String {
    let mut out = definitions(cards);
    continuous_properties(&mut out, cards, slots);
    layers::emit(&mut out, cards, slots, index);
    out.push_str("\npub(crate) fn is_desert_site(card: CardId) -> bool {\n    ");
    let group = ids(cards, |c| {
        c.kind == "Site" && (has!(&c.name, r"(?i)\bdesert\b") || c.subtype("Desert"))
    });
    assert!(!group.is_empty());
    writeln!(out, "matches!(card.0, {group})").unwrap();
    out.push('}');

    out.push_str("\n\npub(crate) fn reactivates_desert_genesis(card: CardId) -> bool {\n    ");
    let group = ids(cards, |c| c.kind == "Site" && c.text == REACTIVATE_DESERT_GENESIS_TEXT);
    assert!(!group.is_empty());
    writeln!(out, "matches!(card.0, {group})").unwrap();
    out.push('}');

    // Pending paid offers serialize the variant name. Keep it stable across
    // catalogue reordering and derive its ID from the same token symbol.
    let paid: BTreeSet<_> = slots.iter().filter_map(|s| s.paid_token).map(|token| token.to_string()).collect();
    out.push_str("\n\n#[derive(Clone, Copy, Debug, PartialEq, Eq)]\n#[cfg_attr(feature = \"ecs-replay\", derive(serde::Serialize))]\npub(crate) enum PaidToken {\n");
    for symbol in &paid {
        writeln!(out, "    {symbol},").unwrap();
    }
    out.push_str("}\nimpl PaidToken {\n    pub(crate) fn card(self) -> CardId {\n        match self {\n");
    for symbol in &paid {
        writeln!(out, "            Self::{symbol} => crate::cards::named::{symbol},").unwrap();
    }
    out.push_str("        }\n    }\n}");
    out.push_str("\n\npub(crate) fn site_genesis(card: CardId) -> Option<crate::ecs::site_genesis::Rule> {\n    use crate::ecs::site_genesis::Rule;\n    match card.0 {\n");
    sites(&mut out, slots);
    for (id, slot) in slots.iter().enumerate() {
        if let Some(kind) = slot.paid_token {
            writeln!(out, "        {id} => Some(Rule::PaidToken(PaidToken::{kind})), // {}", cards[id].name).unwrap();
        }
    }
    out.push_str("        _ => None,\n    }\n}");
    out.push_str("\n\npub(crate) fn temporary_genesis_affinity(card: CardId) -> Option<Thresholds> {\n    match card.0 {\n");
    for (id, slot) in slots.iter().enumerate() {
        if let Some(value) = slot.temporary_affinity {
            writeln!(out, "        {id} => Some({}), // {}", format_affinity(value), cards[id].name).unwrap();
        }
    }
    out.push_str("        _ => None,\n    }\n}");
    out.push('\n');
    minion_types(&mut out, cards);
    ongoing_grants(&mut out, cards, slots);
    out.push_str("\n\npub(crate) fn is_tower_site(card: CardId) -> bool {\n    match card.0 {\n");
    rows(&mut out, cards, |c| {
        (c.kind == "Site" && has!(&c.name, r"(?:\b(?:Tower|Spire)|Watchtower)$"))
            .then(|| "true".into())
    });
    out.push_str("        _ => false,\n    }\n}");
    out.push_str("\n\npub(crate) fn required_cast_region(card: CardId) -> Option<Region> {\n    match card.0 {\n");
    rows(&mut out, cards, |c| {
        let r = match c.required_region()? {
            "surface" => "Surface",
            "underground" => "Underground",
            "underwater" => "Underwater",
            "void" => "Void",
            other => panic!("unknown region {other}"),
        };
        Some(format!("Some(Region::{r})"))
    });
    out.push_str("        _ => None,\n    }\n}");
    out.push_str("\n\npub(crate) fn casts_minion_from_cemetery(card: CardId) -> bool {\n    match card.0 {\n");
    rows(&mut out, cards, |c| {
        (c.kind == "Minion" && c.has(crate::dsl::traits::Property::CastFromCemetery)).then(|| "true".into())
    });
    out.push_str("        _ => false,\n    }\n}");
    out.push_str(
        "\n\npub fn trap_disguise(card: CardId) -> Option<CardId> {\n    match card.0 {\n",
    );
    rows(&mut out, cards, |c| {
        if !c.has(crate::dsl::traits::Property::Trap) {
            return None;
        }
        let i = ELEMENTS
            .iter()
            .position(|k| c.thresholds[k].as_u64().unwrap_or(0) > 0)
            .expect("trap needs a threshold");
        Some(format!(
            "Some(CardId({}))",
            index[["Spire", "Valley", "Wasteland", "Stream"][i]]
        ))
    });
    out.push_str("        _ => None,\n    }\n}");
    out.push_str(
        "\n\npub(crate) fn aura_duration(card: CardId) -> Option<u8> {\n    match card.0 {\n",
    );
    for (id, slot) in slots.iter().enumerate() {
        if let Some(turns) = slot.aura_duration {
            writeln!(out, "        {id} => Some({turns}), // {}", cards[id].name).unwrap();
        }
    }
    out.push_str("        _ => None,\n    }\n}");
    out.push_str("\n\npub(crate) fn strike_damage_heals(card: CardId) -> bool {\n    ");
    let group = ids(slots, |s| s.strikes.iter().copied().any(|(_,rule)|
        rule == super::declarations::StrikePolicy::HealControllerByDealtDamage));
    assert!(!group.is_empty());
    writeln!(out, "matches!(card.0, {group})").unwrap();
    out.push('}');

    out.push_str("\n\npub(crate) fn bearer_gains_faerie(card: CardId) -> bool {\n    ");
    let group = ids(cards, |c| {
        c.kind == "Artifact"
            && c.text
                == "Bearer minion takes no damage from units with 4 or more power, and is also a Faerie."
    });
    assert!(!group.is_empty());
    writeln!(out, "matches!(card.0, {group})").unwrap();
    out.push('}');

    out.push('\n');
    out
}
pub fn unit_casting(cards: &[Card], slots: &[Slots]) -> String {
    let mut out = String::new();
    out.push_str("// @generated by sorcery-codegen — do not edit manually.\nuse crate::cards::{CardDef, CardId, Rarity};\n\npub(super) fn allows_spell(caster: CardId, spell: &CardDef) -> bool {\n    match caster.0 {\n");
    for (id, slot) in slots.iter().enumerate() {
        if let Some(rule) = &slot.spell_restriction {
            writeln!(out, "        {id} => {}, // {}", rule.emit(), cards[id].name).unwrap();
        }
    }
    out.push_str("        _ => true,\n    }\n}");
    out.push('\n');
    out
}
#[path = "prevention_ops.rs"]
mod prevention_ops;
#[path = "prevention.rs"]
mod prevention;
pub use prevention::damage_prevention;

const REDIRECT_DRAW:&str="If he dies from damage taken this way, draw a card.";
fn redirect_binding(c:&Card)->Option<(&'static str,crate::declarations::Redirect,bool)>{
    let mut rows=crate::declarations::REDIRECTIONS.iter().filter_map(|&(kind,clause,rule)|{
        if c.kind!=kind {return None;}
        let rest=c.text.strip_prefix(clause)?.trim();
        (rest.is_empty() || rest==REDIRECT_DRAW).then_some((clause,rule,!rest.is_empty()))
    });
    let first=rows.next()?;
    assert!(rows.next().is_none(),"conflicting redirects");
    Some(first)
}
pub fn damage_redirect(cards: &[Card], slots: &[Slots]) -> String {
    assert_eq!(cards.len(), slots.len());
    let mut out = String::new();
    out.push_str("// @generated by sorcery-codegen — do not edit manually.\nuse super::{Range::*, Recipient::*, Rule};\nuse crate::cards::CardId;\n\npub(super) fn printed_redirection(card: CardId) -> Option<Rule> {\n    match card.0 {\n");
    for &(_,clause,_) in crate::declarations::REDIRECTIONS {
        let mut bindings=cards.iter().enumerate().filter_map(|(id,c)|{
            let (line,rule,draw)=slots[id].redirect?;
            (line==clause).then_some((id,rule,draw,&c.name))
        });
        let (id,rule,draw,name)=bindings.next().expect("missing redirection");
        assert!(bindings.next().is_none(),"duplicate redirection");
        let after=if draw {".draw_on_death()"}else{""};
        let mode=if rule.optional {"optional"}else{"required"};
        writeln!(out,"        {id} => Some(Rule::{mode}({:?}, {:?}){after}), // {name}",rule.protected,rule.reach).unwrap();
    }
    out.push_str("        _ => None,\n    }\n}\n\n");
    let royalty = ids(cards, |card| card.name.split_whitespace().any(|word|
        matches!(word, "King" | "Queen" | "Queene" | "Prince" | "Princess")));
    writeln!(out, "pub(super) fn royalty(card: CardId) -> bool {{ matches!(card.0, {royalty}) }}").unwrap();
    out
}

#[path = "allocations.rs"]
pub(super) mod allocations;
#[path = "borrowing.rs"]
mod borrowing;
#[path="payments.rs"]
pub(crate) mod payments;
#[path="core_plans.rs"]
pub(crate) mod core_plans;
#[path="encounter_rule.rs"]
pub(crate) mod encounter_rule;
#[path="equipment_rule.rs"]
pub(crate) mod equipment_rule;
#[path="permanent_rule.rs"]
pub(crate) mod permanent_rule;
#[path="battle_rule.rs"]
pub(crate) mod battle_rule;
#[path="terrain_rule.rs"]
pub(crate) mod terrain_rule;
#[path="zone_plan.rs"]
pub(crate) mod zone_plan;
#[path="entry_constraint.rs"]
pub(crate) mod entry_constraint;
#[path="prompted_genesis.rs"]
pub(crate) mod prompted_genesis;
#[path="shot_trigger.rs"]
pub(crate) mod shot_trigger;
#[path="shot_rule.rs"]
pub(crate) mod shot_rule;
#[path="minion_rule.rs"]
pub(crate) mod minion_rule;
#[path = "magic.rs"]
pub(crate) mod magic;
#[path="targeted.rs"]
pub(crate) mod targeted;

fn emit_resolutions(out: &mut String, cards: &[Card], slots: &[Slots]) {
    out.push_str("#[allow(dead_code)]\npub(crate) mod resolution {\n");
    out.push_str(&include_str!("resolution_ops.rs").replace("#[derive(", "#[cfg_attr(feature = \"ecs-replay\", derive(serde::Serialize))]\n#[derive("));
    out.push_str("use super::selection::Selection::{self, *};\n");
    out.push_str("type DeploymentFilter = &'static [crate::cards::CardId];\n");
    out.push_str("use crate::cards::CardId as Summoned; use super::named::{Ghoul, Skeleton}; use self::{Timing::*, TurnAction::*, ContactEffect::*, Participants::*, Travel::*, DeckOp::*, Filter::*, Outcome::*, PickCount::*, PickFilter::*, PileAccess::*, Placement::*, Program::*, Reach::*, SearchZone::*, Subject::*};\n");
    out.push_str("impl crate::cards::CardId {\n");
    let mut seen = vec![false; DEFINITIONS.len()];
    for &(event, name) in CHECKPOINTS {
        writeln!(out, "pub(crate) fn {name}_program(self) -> Option<&'static Program> {{ match self.0 {{").unwrap();
        for (id, slot) in slots.iter().enumerate() {
            let Some(index) = slot.programs()[event as usize] else { continue };
            seen[index] = true;
            let program = DEFINITIONS[index].1;
            super::declarations::resolutions::validate(program);
            let expression = match program {
                Program::Order(ops) => format!("Order(&{ops:?})"),
                Program::Find(s) | Program::TapToFind(s) => {
                    let op = if matches!(program, Program::TapToFind(_)) { "TapToFind" } else { "Find" };
                    let super::declarations::resolutions::ops::Search { zones, filter, summon, bound_to_source } = s;
                    format!("{op}(Search {{ zones: &{zones:?}, filter: {filter:?}, summon: {summon:?}, bound_to_source: {bound_to_source} }})")
                }
                Program::DeployAdjacent { top, eligible, also_on_death } => {
                    let ids = cards.iter().enumerate()
                        .filter(|(_, c)| eligible.matches(c))
                        .map(|(id, _)| format!("crate::cards::CardId({id})"))
                        .collect::<Vec<_>>();
                    assert!(!ids.is_empty(), "no eligible cards for {}", eligible.describe());
                    format!("DeployAdjacent {{ top: {top}, eligible: const {{ &[{}] }}, also_on_death: {also_on_death} }}", ids.join(", "))
                }
                _ => format!("{program:?}"),
            };
            writeln!(out, "    {id} => Some(&{expression}), // {}", cards[id].name).unwrap();
        }
        out.push_str("    _ => None,\n} }\n");
    }
    for (i, used) in seen.iter().enumerate() {
        assert!(used, "unbound resolution {}", DEFINITIONS[i].0);
    }
    out.push_str("}\n}\n");
}

#[test]
fn independent_checkpoints_compose_in_any_declaration_order() {
    let mut slots = Slots::default();
    for (id, (_, p)) in DEFINITIONS.iter().enumerate().rev() {
        if matches!(p, Program::MayPushHereAfterMagic { .. } | Program::MayReturnAttackedAllyHere { .. } | Program::RiseOnAllyDeath { .. } | Program::ReturnAtStart { .. } | Program::TapToFind(_) | Program::Order(_) | Program::OnTurn(super::declarations::resolutions::ops::Timing::StartAndEnd, _)) {
            slots.sources.push((id, Bound::Resolution(id)));
        }
    }
    let programs = slots.programs();
    assert!(programs.iter().all(Option::is_some));
    assert_eq!(programs[Checkpoint::Start as usize], programs[Checkpoint::End as usize]);
    assert_ne!(programs[Checkpoint::Genesis as usize], programs[Checkpoint::Activated as usize]);
}

#[test]
#[should_panic(expected = "overlapping resolution checkpoint")]
fn a_second_genesis_cannot_be_silently_shadowed() {
    let slots = Slots {
        sources: DEFINITIONS.iter().enumerate()
            .filter(|(_, (_, p))| matches!(p, Program::Select(_)))
            .take(2).map(|(i, _)| (i, Bound::Resolution(i))).collect(),
        ..Slots::default()
    };
    slots.programs();
}

#[path = "dsl/coverage.rs"]
pub(crate) mod coverage;
