//! Typed selectors for reviewed text. The final builder step produces the
//! compact columns consumed by existing policy emitters and static analysis.
use crate::declarations::Target;
use crate::dsl::selection::Selection;

// Keep policy operands typed until rendering generated Rust or review reports.
macro_rules! policies {
    ($($(#[$attr:meta])* $name:ident { $($variant:ident $(=> $emitted:literal)?),+ $(,)? })+) => {$(
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        $(#[$attr])*
        pub(crate) enum $name { $($variant),+ }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(match self {
                    $(Self::$variant => policies!(@emit $variant $($emitted)?)),+
                })
            }
        }
    )+};
    (@emit $variant:ident) => { stringify!($variant) };
    (@emit $variant:ident $emitted:literal) => { $emitted };
}

policies! {
    #[derive(serde::Serialize)]
    DeckRule {
        MatchingUniquePairs => "requires_unique_pairs",
        UniqueAtlas => "requires_unique_atlas",
    }
    #[derive(serde::Serialize)]
    NamedPermission {
        ImmutableSite => "immutable_site",
        ProtectOwnSite => "protects_own_site",
        AlternateMinionCost => "alternate_minion_cost",
        FireSpellcasterSite => "is_fire_spellcaster_site",
    }
    PrintedRule {
        EruptAtTurnStart => "erupts_at_turn_start",
        EvilOccupancyLifeLoss => "grants_evil_occupancy_life_loss",
        SubmergeAtTurnEnd => "submerges_minions_at_turn_end",
    }
    SimpleGenesis { BreakWards, Scorch, ProtectNearby }
    AuraFieldRule {
        AlliedEarthBuff,
        AlliedEvilBuff,
        AlliedFireBuff,
        MidsummerFaerieMortal,
        SummonAnyMinion,
    }
    OngoingTransport {
        Belly,
    }
    PaidToken {
        FootSoldier,
        Frog,
        Lance,
        Skeleton,
    }
    SingleSitePlacement {
        AnySite,
        EliteOrUniqueSite,
        EmptyVoid,
        NearbySite,
        OrdinaryOrExceptionalSite,
    }
    SiteBoardRule {
        DamageOnNearbySitePlayed,
        FloodAdjacentOncePerTurn,
        PunishNearbyAllyChange,
        SilenceFrontSite,
        SilenceNearbyOtherSites,
        SummonSkeletonOnAdjacentSitePlayed => "SummonOnAdjacentSitePlayed(named::Skeleton)",
    }
    SiteGenesisRule {
        BanishCemeteriesIfThreeDeadMinions,
        BanishDeadMinionsHeal,
        HealNearbyAvatars3,
    }
    SiteStaticRule {
        CastKnightNoThreshold,
        CastMinionDiscountOne,
        EqualizeAirWater,
        EqualizeEarthFire,
        EvilNoPowerHere,
        HalveHealing,
        KillBelowNearby,
    }
    StartDestroyAura {
        AllAndArtifacts,
        DestroyFloodSubmerge,
        SurfaceMinionsAndSites,
    }
    WaterAuraRule {
        AtlanteanFate,
        Drought,
        Flood,
    }
}

type Text = &'static str;
type Occurrences = &'static [Text];

// Match the non-empty lines used by the generated printing snapshot. A
// changed paragraph count requires review even if the header was refreshed.
pub(crate) const fn paragraph(text: Text, position: usize, expected: usize) -> Text {
    let mut start = 0;
    let mut count = 0;
    let mut line = None;
    while start < text.len() {
        let mut end = start;
        while end < text.len() && text.as_bytes()[end] != b'\n' {
            end += 1;
        }
        if end > start {
            if count == position {
                line = Some(text.split_at(end).0.split_at(start).1);
            }
            count += 1;
        }
        start = end + 1;
    }
    assert!(
        count == expected,
        "paragraph count differs from declaration"
    );
    line.expect("missing printed paragraph")
}

pub(crate) const fn opening(text: Text) -> Text {
    paragraph(text, 0, 2)
}

pub(crate) const fn closing(text: Text) -> Text {
    paragraph(text, 1, 2)
}

/// These selectors cover exactly two prose sentences. A new sentence needs
/// review before the previously selected fragments can be used again.
pub(crate) const fn sentences(text: Text) -> (Text, Text) {
    let mut offset = 0;
    let mut boundary = None;
    while offset + 1 < text.len() {
        if text.as_bytes()[offset] == b'.' && text.as_bytes()[offset + 1] == b' ' {
            assert!(boundary.is_none(), "ambiguous sentence boundary");
            boundary = Some(offset + 1);
        }
        offset += 1;
    }
    let (first, second) = text.split_at(boundary.expect("missing sentence boundary"));
    (first, second.split_at(1).1)
}

impl Printed {
    pub(crate) const fn trimmed(self) -> Self {
        Self(self.0, self.1.trim_ascii())
    }

    pub(crate) const fn after_comma(self) -> Self {
        self.comma_clause(false)
    }

    pub(crate) const fn and_clause(self) -> Self {
        self.comma_clause(true)
    }

    // A condition and its outcome can themselves contain a comma. Keep
    // the conjunction with the second clause when selecting ", and …".
    const fn comma_clause(self, require_and: bool) -> Self {
        let mut i = 0;
        let mut result = None;
        while i < self.1.len() {
            if self.1.as_bytes()[i] == b',' {
                let tail = self.1.split_at(i + 1).1.trim_ascii_start();
                if !require_and || matches!(tail.as_bytes(), [b'a', b'n', b'd', b' ', ..]) {
                    assert!(!tail.is_empty(), "empty trailing clause");
                    assert!(result.is_none(), "ambiguous comma boundary");
                    result = Some(tail);
                }
            }
            i += 1;
        }
        Self(self.0, result.expect("missing comma boundary"))
    }
}

/// Single-valued runtime slots cannot represent two matching instructions.
pub(crate) fn unique_match<T>(
    kind: &str,
    context: &str,
    mut hits: impl Iterator<Item = (Text, T)>,
) -> Option<T> {
    let (first, op) = hits.next()?;
    if let Some((second, _)) = hits.next() {
        panic!(
            "ambiguous {} on {context}: {first:?} from {:?} and {second:?} from {:?}",
            std::any::type_name::<T>(), owners(kind, first), owners(kind, second)
        );
    }
    Some(op)
}

/// Each independent policy column can hold one operation. Index the reviewed
/// bytes directly so a renamed or spliced printing uses the same lookup.
pub(crate) struct InstructionIndex<T>(
    std::collections::HashMap<Text, std::collections::HashMap<Text, T>>,
);

pub(crate) fn owners(kind: &str, instruction: &str) -> Vec<Text> {
    super::cards::ALL
        .iter()
        .flat_map(|group| group.iter())
        .filter(|row| {
            row.kind == kind
                && (row.printed == instruction
                    || row.printed.lines().any(|line| line == instruction))
        })
        .map(|row| row.name)
        .collect()
}

impl<T: Clone + PartialEq> InstructionIndex<T> {
    pub(crate) fn new(rows: &[(Text, Text, T)]) -> Self {
        let mut index = Self(Default::default());
        for &(kind, instruction, ref op) in rows {
            let rules = index.0.entry(kind).or_default();
            if let Some(previous) = rules.insert(instruction, op.clone()) {
                assert!(
                    &previous == op,
                    "conflicting {} declarations for {kind} {instruction:?} on {:?}",
                    std::any::type_name::<T>(),
                    owners(kind, instruction)
                );
            }
        }
        index
    }

    pub(crate) fn bind(&self, kind: &str, text: &str, name: &str) -> Option<(Text, T)> {
        let rules = self.0.get(kind)?;
        let mut matches = text
            .split("\n\n")
            .filter_map(|part| rules.get_key_value(part));
        let full = rules.get_key_value(text);
        let (&instruction, op) = matches.next().or(full)?;
        if let Some((_, other)) = full {
            assert!(
                op == other,
                "conflicting paragraph and full printing on {name}: {instruction:?} from {:?} and {text:?} from {:?}",
                owners(kind, instruction),
                owners(kind, text)
            );
        }
        if let Some((&other, _)) = matches.next() {
            assert!(
                instruction != other,
                "duplicate rule on {name}: {instruction:?}"
            );
            panic!(
                "ambiguous {} on {name}: {instruction:?} from {:?} and {other:?} from {:?}",
                std::any::type_name::<T>(),
                owners(kind, instruction),
                owners(kind, other)
            );
        }
        Some((instruction, op.clone()))
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;

    const SHIELD: &str = "Affected sites and units atop them can't be attacked or intercepted.";

    #[test]
    fn identical_policies_share_one_case_sensitive_instruction() {
        let index = InstructionIndex::new(&[
            ("Aura", SHIELD, 1),
            ("Aura", SHIELD, 1),
            ("Aura", "Else.\n\nNow.", 2),
        ]);
        assert_eq!(
            index.bind("Aura", &format!("Other.\n\n{SHIELD}"), "Renamed"),
            Some((SHIELD, 1))
        );
        assert_eq!(
            index.bind("Aura", "Else.\n\nNow.", "Whole"),
            Some(("Else.\n\nNow.", 2))
        );
        assert_eq!(index.bind("Aura", &SHIELD.to_lowercase(), "Case"), None);
        assert_eq!(index.bind("Site", SHIELD, "Wrong kind"), None);
        assert_eq!(index.bind("Aura", "Unknown.", "Missing"), None);
    }

    #[test]
    #[should_panic(expected = "Blizzard\", \"Sandstorm")]
    fn conflicting_shared_instruction_reports_both_printings() {
        InstructionIndex::new(&[("Aura", SHIELD, 1), ("Aura", SHIELD, 2)]);
    }

    #[test]
    fn full_printing_cannot_shadow_a_conflicting_paragraph() {
        let full = "Ward\n\nDraw.";
        let index = InstructionIndex::new(&[("Minion", "Draw.", 1), ("Minion", full, 1)]);
        assert_eq!(index.bind("Minion", full, "Renamed"), Some(("Draw.", 1)));
        let conflict = InstructionIndex::new(&[("Minion", full, 2), ("Minion", "Draw.", 1)]);
        assert!(std::panic::catch_unwind(|| conflict.bind("Minion", full, "Renamed")).is_err());
    }

    #[test]
    #[should_panic(expected = "ambiguous i32 on Spliced")]
    fn cannot_silently_discard_a_second_instruction() {
        let index = InstructionIndex::new(&[("Aura", SHIELD, 1), ("Aura", "Another.", 2)]);
        index.bind("Aura", &format!("{SHIELD}\n\nAnother."), "Spliced");
    }
}

// Resolve structural keys using the same reviewed selectors as the analysis report.
// A renamed synthetic printing inherits a policy by kind and full text.
pub(crate) fn matches_clause(
    card: &crate::Card,
    keys: &Evidence,
    key: &str,
    clause: &str,
) -> bool {
    keys.contains(key)
        && fragment(&card.kind, &card.text, key).is_some_and(|part| {
            part == clause || crate::analysis::unquote(part) == crate::analysis::unquote(clause)
        })
}

#[derive(Default)]
struct Fragments {
    parts: std::collections::HashMap<String, Option<Text>>,
    single: bool,
}

fn fragments(kind: &str, text: &str) -> Option<&'static Fragments> {
    use std::{collections::HashMap, sync::LazyLock};
    type Index = HashMap<Text, HashMap<Text, Fragments>>;
    static INDEX: LazyLock<Index> = LazyLock::new(|| {
        let rows: HashMap<_, _> = super::cards::ALL
            .iter()
            .flat_map(|group| group.iter())
            .map(|row| (row.name, row))
            .collect();
        let mut index = Index::new();
        for line in include_str!("../../spec/occurrences.tsv").lines().skip(1) {
            let mut fields = line.split('\t');
            let row = rows[fields.next().unwrap()];
            let key = format!("{}/{}", fields.next().unwrap(), fields.next().unwrap());
            let selector = fields.nth(1).unwrap();
            let part = crate::analysis::select(row.printed, selector);
            let group = index.entry(row.kind).or_default().entry(row.printed).or_default();
            group.single = group.parts.is_empty() && selector == "TEXT";
            // Some unscoped keyword printings group the same words differently.
            // Never pick a fragment by catalogue order when a policy requests it.
            group.parts
                .entry(key)
                .and_modify(|old| {
                    if *old != Some(part) {
                        *old = None;
                    }
                })
                .or_insert(Some(part));
        }
        index
    });
    INDEX.get(kind)?.get(text)
}

pub(crate) fn fragment(kind: &str, text: &str, key: &str) -> Option<Text> {
    let part = fragments(kind, text)?.parts.get(key)?;
    Some(part.unwrap_or_else(|| panic!("ambiguous {kind} occurrence {key} for {text}")))
}

#[derive(Clone, Copy)]
pub(crate) struct Printed(Text, Text);
pub(crate) const fn whole(kind: Text, text: Text) -> Printed {
    Printed(kind, text)
}
pub(crate) const fn artifact(text: Text) -> Printed {
    Printed("Artifact", text)
}

// An omitted scope is distinct from a companion that owns no evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Evidence {
    Explicit(Occurrences),
    Single(Text, Text),
}

impl Evidence {
    pub(crate) fn iter(self) -> impl Iterator<Item = Text> {
        let (keys, one) = match self {
            Self::Explicit(keys) => (keys, None),
            Self::Single(kind, text) => (&[][..], Some(single_key(kind, text))),
        };
        keys.iter().copied().chain(one)
    }

    pub(crate) fn contains(self, key: &str) -> bool {
        self.iter().any(|k| k == key)
    }

    pub(crate) fn len(self) -> usize {
        self.iter().count()
    }
}

pub(crate) fn single_key(kind: &str, text: &str) -> Text {
    fragments(kind, text)
        .filter(|group| group.single)
        .and_then(|group| group.parts.keys().next())
        .map(String::as_str)
        .unwrap_or_else(|| panic!("expected one full-text occurrence for {kind} {:?}: {text:?}, use .clauses", owners(kind, text)))
}

pub(crate) const fn single(kind: Text, text: Text) -> Scoped {
    Scoped(whole(kind, text), Evidence::Single(kind, text))
}

pub(crate) struct Scoped(Printed, Evidence);
impl Printed {
    /// Another policy already owns the printed occurrence and projects both effects.
    pub(crate) const fn companion(self) -> Scoped {
        Scoped(self, Evidence::Explicit(&[]))
    }

    pub(crate) const fn apply<T>(self, op: T) -> (Text, Text, T) {
        assert!(!self.1.is_empty(), "empty printed rule");
        (self.0, self.1, op)
    }
    pub(crate) const fn clauses(self, keys: Occurrences) -> Scoped {
        assert!(!keys.is_empty(), "a scoped rule needs a printed occurrence");
        let mut i = 0;
        while i < keys.len() {
            let key = keys[i].as_bytes();
            let mut pos = 0;
            while pos < key.len() && key[pos] != b'/' {
                pos += 1;
            }
            assert!(pos > 0 && pos + 1 < key.len(), "expected Hook/ordinal");
            pos += 1;
            while pos < key.len() {
                assert!(key[pos].is_ascii_digit(), "invalid occurrence ordinal");
                pos += 1;
            }
            i += 1;
        }
        Scoped(self, Evidence::Explicit(keys))
    }
}
impl Scoped {
    pub(crate) const fn apply<T>(self, op: T) -> (Text, Text, Evidence, T) {
        let Scoped(Printed(kind, text), keys) = self;
        (kind, text, keys, op)
    }
}

pub(crate) struct PrintedInstruction(Text);
pub(crate) const fn instruction(text: Text) -> PrintedInstruction {
    assert!(!text.is_empty(), "empty instruction");
    PrintedInstruction(text)
}
impl PrintedInstruction {
    pub(crate) const fn apply<T>(self, op: T) -> (Text, T) {
        (self.0, op)
    }
    pub(crate) const fn target(self, target: Target) -> Targeted {
        assert!(!matches!(target, Target::None), "target requires a subject, use .untargeted()");
        Targeted(self.0, target)
    }
    pub(crate) const fn choose(self, subject: Target) -> Chosen {
        assert!(!matches!(subject, Target::None), "choose requires a subject, use .untargeted()");
        Chosen(self.0, subject)
    }
    pub(crate) const fn untargeted(self) -> Untargeted {
        Untargeted(self.0)
    }
}
pub(crate) struct Targeted(Text, Target);
pub(crate) struct Untargeted(Text);
pub(crate) struct Chosen(Text, Target);
impl Chosen {
    pub(crate) const fn apply<T>(self, op: T) -> (Text, Option<Selection<Target>>, T) {
        (self.0, Some(Selection::Choose(self.1)), op)
    }
}
pub(crate) struct CastBy<C>(Text, Target, C);
impl Targeted {
    pub(crate) const fn immediate(
        self,
        op: crate::declarations::ImmediateMagicRuleSpec,
    ) -> (Text, Target, crate::declarations::ImmediateMagicRuleSpec) {
        (self.0, self.1, op)
    }

    pub(crate) const fn apply<T>(self, op: T) -> (Text, Option<Selection<Target>>, T) {
        (self.0, Some(Selection::Target(self.1)), op)
    }
    pub(crate) const fn cast_by<C>(self, caster: C) -> CastBy<C> {
        CastBy(self.0, self.1, caster)
    }
}
impl Untargeted {
    // Immediate and caster-specific tables encode absence with a sentinel.
    pub(crate) const fn immediate(
        self,
        op: crate::declarations::ImmediateMagicRuleSpec,
    ) -> (Text, Target, crate::declarations::ImmediateMagicRuleSpec) {
        (self.0, Target::None, op)
    }

    pub(crate) const fn cast_by<C>(self, caster: C) -> CastBy<C> {
        CastBy(self.0, Target::None, caster)
    }

    pub(crate) const fn apply<T>(self, op: T) -> (Text, Option<Selection<Target>>, T) {
        (self.0, None, op)
    }
}
impl<C: Copy> CastBy<C> {
    pub(crate) const fn apply<T>(self, op: T) -> (Text, Target, C, T) {
        (self.0, self.1, self.2, op)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untargeted_instructions_preserve_each_table_shape() {
        use crate::declarations::ImmediateMagicRuleSpec::NextStrikeDamageBonus;
        let text = super::super::book::CriticalStrike::TEXT;
        let effect = NextStrikeDamageBonus { stacks: 1 };
        assert_eq!(instruction(text).untargeted().apply(effect), (text, None, effect));
        assert_eq!(
            instruction(text).untargeted().immediate(effect),
            (text, Target::None, effect)
        );
        assert_eq!(
            instruction(text).untargeted().cast_by(1).apply(effect),
            (text, Target::None, 1, effect)
        );
    }

    #[test]
    #[should_panic(expected = "target requires a subject")]
    fn target_cannot_be_absent() {
        instruction("Draw.").target(Target::None);
    }

    #[test]
    #[should_panic(expected = "choose requires a subject")]
    fn choice_cannot_be_absent() {
        instruction("Draw.").choose(Target::None);
    }

    #[test]
    fn paragraph_order_uses_catalogue_text_and_skips_blank_lines() {
        let text = "Airborne, Ward\n\nTap → Shoot.";
        assert_eq!(paragraph(text, 0, 2), "Airborne, Ward");
        assert_eq!(paragraph(text, 1, 2), "Tap → Shoot.");
    }

    #[test]
    #[should_panic(expected = "paragraph count differs")]
    fn changed_paragraph_count_requires_review() {
        paragraph("First.\n\nNew.\n\nLast.", 1, 2);
    }

    #[test]
    fn repeated_identical_lines_keep_their_positions() {
        let text = "Ward\n\nDraw.\n\nDraw.";
        assert_eq!(paragraph(text, 1, 3), "Draw.");
        assert_eq!(paragraph(text, 2, 3), "Draw.");
    }

    #[test]
    #[should_panic(expected = "ambiguous sentence boundary")]
    fn a_third_sentence_requires_new_boundaries() {
        sentences("First. Second. Third.");
    }

    #[test]
    fn trailing_clauses_preserve_case_and_sentence_punctuation() {
        let minion = opening(super::super::book::IgnisRex::TEXT);
        let magic = sentences(super::super::book::WarpSpasm::TEXT).0;
        assert_eq!(whole("Minion", minion).after_comma().1, "Immune to fire damage");
        assert_eq!(whole("Magic", magic).and_clause().1,
            "and whenever it attacks and kills a unit, it untaps.");
    }

    #[test]
    #[should_panic(expected = "missing comma boundary")]
    fn trailing_clause_needs_a_boundary() {
        whole("Magic", "Draw.").after_comma();
    }

    #[test]
    #[should_panic(expected = "empty trailing clause")]
    fn trailing_clause_cannot_be_empty() {
        whole("Magic", "Draw, ").after_comma();
    }

    #[test]
    #[should_panic(expected = "ambiguous comma boundary")]
    fn multiple_conjunctions_require_review() {
        whole("Magic", "Draw, and untap, and strike.").and_clause();
    }

    #[test]
    fn implicit_scope_requires_a_unique_complete_ledger_instruction() {
        let text = super::super::book::AcidRain::TEXT;
        assert_eq!(single_key("Aura", text), "Static/0");
        assert!(std::panic::catch_unwind(|| single_key("Site", text)).is_err());
        assert!(std::panic::catch_unwind(|| single_key("Aura", &text.to_lowercase())).is_err());
        assert!(std::panic::catch_unwind(|| single_key("Magic", super::super::book::Riptide::TEXT)).is_err());
        assert!(std::panic::catch_unwind(|| single_key("Minion", super::super::book::CerberusInChains::TEXT)).is_err());
    }

    #[test]
    #[should_panic(expected = "expected one full-text occurrence")]
    fn shared_text_needs_explicit_evidence_even_when_keys_agree() {
        single_key("Magic", super::super::book::Firebolts::TEXT);
    }

    #[test]
    fn reordered_clauses_keep_their_ledger_identity() {
        let text = super::super::book::Blaze::TEXT;
        assert_eq!(
            fragment("Magic", text, "Cast/3"),
            Some("When it stops, each unit along the trail takes 2 damage.")
        );
        assert!(fragment("Minion", text, "Cast/3").is_none());
        assert!(fragment("Magic", text, "Cast/4").is_none());
    }

    #[test]
    #[should_panic(expected = "ambiguous Minion occurrence")]
    fn conflicting_keyword_groupings_cannot_select_a_scoped_policy() {
        fragment("Minion", super::super::book::Spirit::TEXT, "Keyword/0");
    }

    #[test]
    fn selectors_preserve_repeated_occurrences() {
        let keys = &["Genesis/0", "Genesis/1"];
        let rule = whole("Minion", "Draw. Draw.").clauses(keys).apply(2);
        assert_eq!(rule, ("Minion", "Draw. Draw.", Evidence::Explicit(keys), 2));
    }

    #[test]
    #[should_panic(expected = "invalid occurrence ordinal")]
    fn reject_malformed_clause() {
        whole("Site", "Draw.").clauses(&["Genesis/x"]);
    }

    #[test]
    #[should_panic(expected = "printed occurrence")]
    fn missing_evidence_requires_an_explicit_companion() {
        whole("Avatar", "Draw.").clauses(&[]);
    }
}

/// Name-bound references are reserved for print corrections, named objects
/// and rules whose existing consumer requires a physical definition.
pub(crate) struct Named(Text);
pub(crate) const fn named(name: Text) -> Named {
    assert!(!name.is_empty(), "empty source name");
    Named(name)
}
impl Named {
    pub(crate) const fn apply<T>(self, effect: T) -> (Text, T) {
        (self.0, effect)
    }
    pub(crate) const fn when(self, printed: Text) -> Printed {
        Printed(self.0, printed)
    }
}

pub(crate) struct AtTime<S, T>(S, T);
impl Printed {
    pub(crate) const fn at<T>(self, timing: T) -> AtTime<Printed, T> {
        AtTime(self, timing)
    }
}
impl<T: Copy> AtTime<Printed, T> {
    pub(crate) const fn apply<A>(self, action: A) -> (Text, Text, T, A) {
        let AtTime(Printed(kind, text), timing) = self;
        (kind, text, timing, action)
    }
}
impl PrintedInstruction {
    pub(crate) const fn when<C>(self, condition: C) -> AtTime<Text, C> {
        AtTime(self.0, condition)
    }
}
impl<C: Copy> AtTime<Text, C> {
    pub(crate) const fn grant<A>(self, grant: A) -> (Text, C, A) {
        (self.0, self.1, grant)
    }
}

/// Match a whole printing. Each policy can apply to several different
/// definitions, but a definition cannot acquire conflicting policies.
pub(crate) fn exact<T: Copy>(card: &crate::Card, rules: &[(Text, Text, T)]) -> Option<T> {
    let mut hits = rules
        .iter()
        .filter(|(kind, text, _)| card.kind == *kind && card.text == *text);
    let op = hits.next()?.2;
    assert!(
        hits.next().is_none(),
        "ambiguous printed rule on {}",
        card.name
    );
    Some(op)
}

// A registered instruction with one numeric operand is also its grammar.
// Preserve the exact prefix and suffix, including costs, conditions and timing.
pub(crate) fn number_in(printed: &str, expected: i16, line: &str) -> Option<Result<i16, ()>> {
    let digit = printed
        .find(|c: char| c.is_ascii_digit())
        .expect("missing printed amount");
    let signed = printed[..digit].ends_with(['+', '-']);
    let start = digit - usize::from(signed);
    let end = printed[digit..]
        .find(|c: char| !c.is_ascii_digit())
        .map_or(printed.len(), |n| digit + n);
    let (prefix, suffix) = (&printed[..start], &printed[end..]);
    let body = line.strip_prefix(prefix)?;
    assert!(
        !suffix.contains(|c: char| c.is_ascii_digit()),
        "ambiguous numeric instruction: {printed}"
    );
    assert_eq!(
        printed[start..end].parse(),
        Ok(expected),
        "operand mismatch: {printed}"
    );
    let number = body.strip_suffix(suffix).and_then(|value| {
        if !signed && value.starts_with(['+', '-']) {
            return None;
        }
        value.parse().ok()
    });
    Some(number.ok_or(()))
}

#[test]
fn numbers_preserve_the_rest_of_the_instruction() {
    let bind = |line| number_in("Other allies have +1 power.", 1, line);
    assert_eq!(bind("Other allies have -3 power."), Some(Ok(-3)));
    assert_eq!(bind("Other enemies have +1 power."), None);
    assert_eq!(bind("Other allies have +1 power this turn."), Some(Err(())));
    assert_eq!(bind("Other allies have +99999 power."), Some(Err(())));
}
