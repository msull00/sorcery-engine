//! Costs and choices declared when a spell is cast.
//!
//! The rules declare every cost and target before a spell goes on the storyline. A card
//! describes what it adds with a [`CostRule`]: an additional cost, an alternative cost that
//! replaces mana, offerings that reduce the mana cost, or extra targets bought with mana.
//! A cast of such a card opens a declaration. The caster answers each step, and the cast is
//! then applied once with the whole declaration in force. The quote functions read the
//! declaration, and the commit step pays what is not mana. A declaration the engine cannot
//! complete never opens: the cast is not offered, and a submitted action is refused.
//!
//! The offer identifies the operand's domain. Unit IDs, artifact IDs and site
//! squares can coincide numerically and must remain distinct during validation.

use crate::game::ActionError;
use crate::engine::CastDeclaration;
use crate::cards::CardId;
use crate::effects::{NoopRegistry, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, CastSource, CastTarget, CemeteryCard, CostChoice};
use crate::ecs::prompt::PromptFrame;
use crate::grid::Loc;
use crate::state::{GameState, PlayerId, Unit};
use smallvec::SmallVec;

/// Groups at or above this index are the options of a rule's required cost.
const REQUIRED: u8 = 100;
/// The group of extra targets.
const TARGETS: u8 = REQUIRED - 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Zone {
    Realm,
    Artifacts,
    Hand,
    Cemetery,
    EitherCemetery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Fate {
    Sacrifice,
    Banish,
    /// A card in hand goes to its owner's cemetery.
    Discard,
}

/// A unit or card a rule may take as part of the cost.
pub(crate) struct Candidate<'a> {
    pub(crate) card: CardId,
    pub(crate) unit: Option<&'a Unit>,
    /// An artifact a unit carries. Uncarried artifacts have no controller.
    pub(crate) carried: bool,
}

impl Candidate<'_> {
    fn of(card: CardId) -> Candidate<'static> {
        Candidate { card, unit: None, carried: false }
    }
}

/// What a cast knows before its costs are chosen.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Facts {
    pub(crate) card: CardId,
    pub(crate) caster: Option<u16>,
    pub(crate) dest: Option<Loc>,
    pub(crate) target_unit: Option<u16>,
}

#[derive(Clone, Copy)]
pub(crate) enum CostSubject { Site, Minion, AtDestination, KnightSirOrDame, CarriedTreasure, AccordOrMortal }

/// Cards or units taken as a cost, in groups that share a filter and an effect on the price.
pub(crate) struct Offering {
    pub(crate) zones: &'static [Zone],
    pub(crate) fate: Fate,
    pub(crate) subject: CostSubject,
    /// Mana the cast costs less for each one offered.
    pub(crate) reduces: u16,
    /// The most a player can offer. `u8::MAX` means as many as still lower the price.
    pub(crate) max: u8,
}

pub(crate) enum Pay {
    Life(u16),
    Offer(Offering),
}

/// Extra targets, each bought with mana. `candidates` lists the legal next targets. A cast needs
/// at least `min` of them and takes at most `max`.
pub(crate) struct Extra {
    /// Targets the cast must declare before it can be finished.
    pub(crate) min: u8,
    pub(crate) mana_each: u16,
    pub(crate) max: u8,
    pub(crate) domain: ExtraDomain,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtraDomain {
    OrderedSites,
    AboveBurrowed,
    TappedVictim,
    NearbyChain,
}

impl Extra {
    pub(crate) fn choices(
        &self, state: &GameState, caster: &Unit, card: CardId, first: Option<u16>, chosen: &[u16],
    ) -> SmallVec<[u16; 8]> {
        match self.domain {
            ExtraDomain::AboveBurrowed => first.map_or_else(SmallVec::new, |actor| {
                let ctx = crate::effects::EffectCtx { source_card: card, ..crate::effects::EffectCtx::from_unit(caster) };
                crate::catalog::spell_sequences::drag_targets(state, &ctx, actor)
            }),
            ExtraDomain::OrderedSites => crate::catalog::area_effects::ordered_sites(state, caster, chosen, self.min),
            ExtraDomain::TappedVictim => match first {
                Some(id) if chosen.is_empty() => crate::catalog::spell_sequences::tapped_victims(state, caster, caster.controller, id, None),
                _ => SmallVec::new(),
            },
            ExtraDomain::NearbyChain => crate::catalog::cast_costs::chain_targets(state, caster, first, chosen),
        }
    }

    fn target_action(&self, id: u16) -> Action {
        match self.domain {
            ExtraDomain::OrderedSites => Action::ChooseSquare { sq: Some(u8::try_from(id).expect("site candidates are board squares")) },
            ExtraDomain::AboveBurrowed | ExtraDomain::TappedVictim | ExtraDomain::NearbyChain => Action::ChooseUnit { unit_id: id },
        }
    }

    fn candidates(&self, state: &GameState, player: PlayerId, facts: &Facts, chosen: &[u16]) -> SmallVec<[u16; 8]> {
        let Some(caster) = facts.caster_at_origin(state, player) else { return SmallVec::new() };
        self.choices(state, &caster, facts.card, facts.target_unit, chosen)
    }

    /// Some spells bind an optional target for each eligible ally. Skipping
    /// one such ally must not reassign the rest of the targets on resolution.
    fn next_actor(
        &self, state: &GameState, player: PlayerId, facts: &Facts, declared: &Declared,
    ) -> Option<(u16, SmallVec<[u16; 8]>)> {
        if self.domain != ExtraDomain::AboveBurrowed { return None; }
        let caster = facts.caster_at_origin(state, player)?;
        state.units.iter().find_map(|unit| {
            if unit.controller != player || declared.items.iter().any(|item| {
                matches!(item.what, What::Assignment { actor, .. } if actor == unit.id)
            }) {
                return None;
            }
            let targets = self.choices(state, &caster, facts.card, Some(unit.id), &[]);
            (!targets.is_empty()).then_some((unit.id, targets))
        })
    }
}

impl Facts {
    fn caster_at_origin(&self, state: &GameState, player: PlayerId) -> Option<Unit> {
        let caster_id = self.caster?;
        let mut caster = state.unit_index(caster_id).map(|i| state.units[i]).or_else(|| {
            crate::casting::permanent::artifact_caster(state, player, caster_id, self.card)
                .map(|a| crate::casting::permanent::caster_at_artifact(state, player, a))
        })?;
        if let Some(at) = self.dest {
            caster.sq = at.sq;
            caster.region = at.region;
            caster.footprint = None;
        }
        Some(caster)
    }
}

pub(crate) fn extra(card: CardId) -> Option<&'static Extra> {
    rule_of(card)?.extra_targets.as_ref()
}

fn locked(state: &GameState, player: PlayerId, card: CardId) -> Option<&Locked> {
    state.cast_costs.locked.iter().rev().find(|d| d.player == player && d.card == card)
}

pub(crate) fn locked_targets(state: &GameState, player: PlayerId, card: CardId) -> &[u16] {
    locked(state, player, card).map_or(&[], |d| d.targets.as_slice())
}

pub(crate) fn assigned_actor(state: &GameState, player: PlayerId, card: CardId, index: usize) -> Option<u16> {
    locked(state, player, card)?.actors.get(index).copied()
}

pub(crate) struct CostRule {
    /// Pay exactly one of these, or the spell cannot be cast.
    pub(crate) required: &'static [Pay],
    pub(crate) optional: &'static [Offering],
    /// Discard a random card rather than pay the mana cost.
    pub(crate) discard_random_for_mana: bool,
    pub(crate) extra_targets: Option<Extra>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum What {
    Life(u16),
    Unit(u16),
    Artifact(u16),
    Hand(CardId),
    Cemetery { owner: PlayerId, card: CardId },
    Target(u16),
    Assignment { actor: u16, target: Option<u16> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Item {
    group: u8,
    what: What,
}

/// The costs and targets a caster has chosen so far.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Declared {
    pub(crate) card: CardId,
    // Only a physical cast from this hand reserves a payment candidate.
    // A copy, stolen spell or cemetery cast leaves even equal names available.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    hand_slot: Option<usize>,
    items: SmallVec<[Item; 8]>,
    pub(crate) alternative: bool,
}

impl Declared {
    fn new(card: CardId, hand_slot: Option<usize>) -> Self {
        Self { card, hand_slot, items: SmallVec::new(), alternative: false }
    }

    /// The extra targets, in the order they were declared.
    pub(crate) fn targets(&self) -> impl Iterator<Item = u16> + '_ {
        self.items.iter().filter_map(|item| match item.what {
            What::Target(id) => Some(id),
            What::Assignment { target, .. } => target,
            _ => None,
        })
    }

    /// The first card taken from a hand or cemetery.
    pub(crate) fn first_card(&self) -> Option<CardId> {
        self.items.iter().find_map(|item| match item.what {
            What::Hand(card) | What::Cemetery { card, .. } => Some(card),
            _ => None,
        })
    }

    fn count(&self, group: u8) -> usize {
        self.items.iter().filter(|item| item.group == group).count()
    }

    fn has(&self, what: What) -> bool {
        self.items.iter().any(|item| item.what == what)
    }
}

/// A cast waiting for its caster to finish declaring costs.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Pending {
    player: PlayerId,
    action: Action,
    facts: Facts,
    declared: Declared,
}

/// A paid declaration that carries its targets to the spell's resolution.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Locked {
    pub(crate) player: PlayerId,
    pub(crate) card: CardId,
    pub(crate) targets: SmallVec<[u16; 8]>,
    /// For assignments, each target has an acting ally. Declines are omitted.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "SmallVec::is_empty"))]
    actors: SmallVec<[u16; 4]>,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct CastCosts {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    // Freeze the legal domain and its continuation together. Re-reading a
    // decision must never replay candidate casts on cloned game states.
    pending: Option<Box<PromptFrame<Pending, Choice>>>,
    /// Set only while the declared cast is being applied.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) declared: Option<Declared>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    locked: Vec<Locked>,
    /// Blood Mana: the player's next spell costs life instead of mana.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "is_unarmed"))]
    pub(crate) blood_mana: [u8; 2],
    /// What the last spell paid for with mana or life cost, without access fees or other payments.
    #[cfg_attr(feature = "ecs-replay", serde(skip))]
    last_price: u16,
}

impl CastCosts {
    pub(crate) const EMPTY: Self = Self {
        pending: None,
        declared: None,
        locked: Vec::new(),
        blood_mana: [0; 2],
        last_price: 0,
    };
}

#[cfg(feature = "ecs-replay")]
fn is_unarmed(armed: &[u8; 2]) -> bool {
    *armed == [0;2]
}

impl CastCosts {
    #[cfg(feature = "ecs-replay")]
    pub(crate) fn is_empty(&self) -> bool {
        self.pending.is_none()
            && self.declared.is_none()
            && self.locked.is_empty()
            && is_unarmed(&self.blood_mana)
    }
}

fn rule_of(card: CardId) -> Option<&'static CostRule> {
    card.payment()
        .or_else(|| crate::catalog::area_effects::rule(card))
        .or_else(|| crate::catalog::spell_sequences::rule(card))
}

// ---------------------------------------------------------------------------
// Blood Mana: spells cost life while it is armed.
// ---------------------------------------------------------------------------

/// What `player` can spend on a spell: mana, or life while Blood Mana is armed.
pub(crate) fn budget(state: &GameState, player: PlayerId) -> u16 {
    let rate=state.cast_costs.blood_mana[usize::from(player)];
    if rate==0 {
        return state.available_mana(player);
    }
    if player != state.active_player {
        return 0;
    }
    state
        .avatar_of(player)
        .filter(|avatar| !avatar.deaths_door)
        .map_or(0, |avatar| avatar.life.max(0) as u16 / u16::from(rate))
}

/// Access is a separate mana payment, including when a spell costs life.
pub(crate) fn budget_after_access(state: &GameState, player: PlayerId, access: u16) -> Option<u16> {
    if state.cast_costs.blood_mana[usize::from(player)] == 0 {
        return state.available_mana(player).checked_sub(access);
    }
    (state.available_mana(player) >= access).then(|| budget(state, player))
}

/// Pay a spell's cost with mana, or with life while Blood Mana is armed. Paying consumes it.
pub(crate) fn spend(state: &mut GameState, player: PlayerId, amount: u16) {
    state.cast_costs.last_price = amount;
    let rate=std::mem::take(&mut state.cast_costs.blood_mana[usize::from(player)]);
    if rate!=0 {
        let amount=amount.saturating_mul(rate.into());
        crate::effects::lose_avatar_life(state, player, i16::try_from(amount).unwrap_or(i16::MAX));
    } else {
        state.record_mana_spent(player, amount);
    }
}

pub(crate) fn arm_blood_mana(state: &mut GameState, player: PlayerId, rate:u8) {
    state.cast_costs.blood_mana[usize::from(player)] = rate;
}

pub(crate) fn on_turn_end(state: &mut GameState) {
    state.cast_costs.blood_mana = [0; 2];
    state.cast_costs.locked.clear();
}

// ---------------------------------------------------------------------------
// Reading the declaration while a cast is quoted.
// ---------------------------------------------------------------------------

fn active(state: &GameState, card: CardId) -> Option<(&'static CostRule, &Declared)> {
    let declared = state.cast_costs.declared.as_ref().filter(|declared| declared.card == card)?;
    Some((rule_of(card)?, declared))
}

pub(crate) fn declared_access(state: &GameState, card: CardId) -> u16 {
    if active(state, card).is_some_and(|(_, declared)| {
        declared.items.iter().any(|item| matches!(item.what, What::Cemetery { .. }))
    }) {
        crate::collection::access_cost(state).into()
    } else {
        0
    }
}

/// The mana the declared extra targets of `card` add. Count it before any reduction.
pub(crate) fn declared_extra(state: &GameState, card: CardId) -> u16 {
    active(state, card).map_or(0, |(rule, declared)| {
        rule.extra_targets.as_ref().map_or(0, |extra| {
            extra.mana_each.saturating_mul(declared.targets().count() as u16)
        })
    })
}

/// The mana price of `card` once the declared offerings reduce it.
pub(crate) fn declared_price(state: &GameState, card: CardId, price: u16) -> u16 {
    let Some((rule, declared)) = active(state, card) else { return price };
    let reduction: u16 = declared
        .items
        .iter()
        .filter_map(|item| rule.optional.get(usize::from(item.group)).map(|offering| offering.reduces))
        .sum();
    price.saturating_sub(reduction)
}

/// The mana price of `card` for the cast being quoted. A declared alternative cost replaces the
/// printed price; an offer assumes the cheaper of the two when a card can be discarded.
pub(crate) fn alternative_price(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    source: Option<CastSource>,
    normal: u16,
    alternative: impl FnOnce() -> u16,
) -> u16 {
    let Some(source) = source else { return normal };
    if !rule_of(card).is_some_and(|rule| rule.discard_random_for_mana) {
        return normal;
    }
    if let Some(declared) = state.cast_costs.declared.as_ref().filter(|declared| declared.card == card) {
        return if declared.alternative { alternative() } else { normal };
    }
    if payment_cards(state, player, source.hand_slot()).next().is_some() {
        normal.min(alternative())
    } else {
        normal
    }
}

/// The price of a permanent after its declared offerings, or the best case for an offer.
pub(crate) fn priced(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    cost: u16,
    caster: u16,
    dest: Option<Loc>,
    offer: Option<CastSource>,
) -> u16 {
    if rule_of(card).is_none() {
        return cost;
    }
    if active(state, card).is_some() {
        return declared_price(state, card, cost);
    }
    if let Some(source) = offer {
        cost.saturating_sub(max_reduction(state, player, card, caster, source, dest))
    } else {
        cost
    }
}

/// The minion a declared cast of `card` enters as a copy of.
pub(crate) fn copy_form(state: &GameState, card: CardId) -> Option<CardId> {
    active(state, card).filter(|_| matches!(card.payment_result(),Some(crate::catalog::cast_costs::CastResult::CopyOffered)))?.1.first_card()
}

/// The most an offer may assume the declared offerings can reduce the mana cost.
pub(crate) fn max_reduction(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster: u16,
    source: CastSource,
    dest: Option<Loc>,
) -> u16 {
    let Some(rule) = rule_of(card) else { return 0 };
    let facts = Facts {
        card,
        caster: Some(caster),
        dest,
        target_unit: None,
    };
    let mut total = 0u16;
    let mut from_cemetery = 0u16;
    for offering in rule.optional.iter().filter(|offering| offering.reduces > 0) {
        let declared = Declared::new(card, source.hand_slot());
        let mut room = usize::from(offering.max);
        for candidate in candidates(state, player, &facts, offering, &declared) {
            let take = room.min(candidate.remaining);
            let reduction = offering.reduces.saturating_mul(take as u16);
            if matches!(candidate.what, What::Cemetery { .. }) {
                from_cemetery = from_cemetery.saturating_add(reduction);
            }
            total = total.saturating_add(reduction);
            room -= take;
            if room == 0 { break; }
        }
    }
    if from_cemetery == 0 {
        return total;
    }
    // Optional payments may skip the pile entirely. A declaration which
    // accesses it pays once, even if several cards are offered.
    let access = u16::from(crate::collection::access_cost(state));
    let Some(after) = budget_after_access(state, player, access) else {
        return total - from_cemetery;
    };
    let access_in_spell_budget = budget(state, player) - after;
    total - from_cemetery.min(access_in_spell_budget)
}

/// Whether some declaration of the required cost exists, so the spell can be offered at all.
/// A known caster cannot be part of its own cost.
pub(crate) fn declarable(
    state: &GameState, player: PlayerId, card: CardId, hand_slot: Option<usize>, caster: Option<u16>,
) -> bool {
    let Some(rule) = rule_of(card) else { return true };
    // A primary target can determine the extra choices. Its offer must check
    // those choices with the actual binding, which is unavailable here.
    if let Some(extra) = rule.extra_targets.as_ref().filter(|extra| {
        extra.min > 0 && crate::catalog::magic::target_spec(card) == crate::effects::TargetSpec::None
    }) {
        let reachable = state.units.iter().any(|unit| {
            unit.controller == player && {
                let facts = Facts {
                    card,
                    caster: Some(unit.id),
                    dest: None,
                    target_unit: None,
                };
                extra.candidates(state, player, &facts, &[]).len() >= usize::from(extra.min)
            }
        });
        if !reachable {
            return false;
        }
    }
    if rule.required.is_empty() {
        return true;
    }
    let facts = Facts { card, caster, dest: None, target_unit: None };
    let declared = Declared::new(card, hand_slot);
    rule.required.iter().any(|pay| match pay {
        Pay::Life(amount) => life_payable(state, player, *amount),
        Pay::Offer(offering) => !candidates(state, player, &facts, offering, &declared).is_empty(),
    })
}

fn life_payable(state: &GameState, player: PlayerId, amount: u16) -> bool {
    state
        .avatar_of(player)
        .is_some_and(|avatar| !avatar.deaths_door && avatar.life >= i16::try_from(amount).unwrap_or(i16::MAX))
}

impl CastSource {
    fn hand_slot(self) -> Option<usize> {
        match self {
            Self::Hand(index) => Some(index),
            _ => None,
        }
    }
}

/// Iterate the acting seat's remaining occurrences without copying the hand.
fn payment_cards(
    state: &GameState,
    player: PlayerId,
    reserved: Option<usize>,
) -> impl Clone + Iterator<Item = (usize, CardId)> + '_ {
    state.players[usize::from(player)].hand.iter().copied().enumerate()
        .filter(move |(slot, _)| Some(*slot) != reserved)
}

// Keep a stable row even when its final copy has been selected. Its
// position still bounds the next pick in a canonical declaration.
#[derive(Clone, Copy)]
struct OfferRow {
    action: Action,
    what: What,
    remaining: usize,
}

fn candidates(
    state: &GameState,
    player: PlayerId,
    facts: &Facts,
    offering: &Offering,
    declared: &Declared,
) -> SmallVec<[OfferRow; 8]> {
    let mut out = SmallVec::new();
    for zone in offering.zones {
        match zone {
            Zone::Realm => {
                for unit in state.units.iter() {
                    let what = What::Unit(unit.id);
                    if unit.controller == player
                        && !unit.is_avatar
                        && !unit.marked_for_death
                        && Some(unit.id) != facts.caster
                        && (offering.fate != Fate::Banish || !crate::catalog::minion_restrictions::cannot_be_banished(state, unit))
                        && offering.subject.accepts(state, facts, &Candidate { card: unit.physical_card(), unit: Some(unit), carried: false })
                    {
                        out.push(OfferRow { action: Action::ChooseUnit { unit_id: unit.id }, what, remaining: usize::from(!declared.has(what)) });
                    }
                }
            }
            Zone::Artifacts => {
                for artifact in state.artifacts.iter() {
                    let what = What::Artifact(artifact.id);
                    if state.artifact_controller(artifact) == Some(player)
                        && offering.subject.accepts(state, facts, &Candidate { carried: artifact.carried_by.is_some(), ..Candidate::of(artifact.card) })
                    {
                        out.push(OfferRow { action: Action::ChooseArtifact { artifact_id: Some(artifact.id) }, what, remaining: usize::from(!declared.has(what)) });
                    }
                }
            }
            Zone::Hand => {
                let hand = payment_cards(state, player, declared.hand_slot);
                let mut seen: SmallVec<[CardId; 8]> = SmallVec::new();
                for (index, card) in hand.clone() {
                    if seen.contains(&card) {
                        continue;
                    }
                    seen.push(card);
                    let have = hand.clone().filter(|&(_, other)| other == card).count();
                    let used = declared
                        .items
                        .iter()
                        .filter(|item| item.what == What::Hand(card))
                        .count();
                    if offering.subject.accepts(state, facts, &Candidate::of(card)) {
                        out.push(OfferRow {
                            action: payment(CostChoice::OfferHand { hand_idx: index }),
                            what: What::Hand(card),
                            remaining: have.saturating_sub(used),
                        });
                    }
                }
            }
            Zone::Cemetery | Zone::EitherCemetery => {
                let either = matches!(zone, Zone::EitherCemetery);
                for (owner, cemetery) in state.accessible_cemeteries(player, either) {
                    for (index, &card) in cemetery.iter().enumerate() {
                        if cemetery[..index].contains(&card)
                            || !offering.subject.accepts(state, facts, &Candidate::of(card))
                        {
                            continue;
                        }
                        let what = What::Cemetery { owner, card };
                        let used = declared.items.iter().filter(|item| item.what == what).count();
                        let have = cemetery.iter().filter(|&&other| other == card).count();
                        out.push(OfferRow {
                            action: Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) },
                            what,
                            remaining: have.saturating_sub(used),
                        });
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Validation and payment.
// ---------------------------------------------------------------------------

/// Refuse a declaration that no longer matches the realm. Runs while the cast is quoted.
pub(crate) fn validate(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster: u16,
    dest: Option<Loc>,
    target_unit: Option<u16>,
) -> Result<(), ActionError> {
    let Some((rule, declared)) = active(state, card) else { return Ok(()) };
    let facts = Facts { card, caster: Some(caster), dest, target_unit };
    let mut replay = Declared::new(card, declared.hand_slot);
    for &item in &declared.items {
        if !offered(state, player, &facts, rule, &replay, item) {
            return Err(ActionError::InvalidChoice("illegal cost declaration"));
        }
        replay.items.push(item);
    }
    if !rule.required.is_empty() && !declared.items.iter().any(|item| item.group >= REQUIRED) {
        return Err(ActionError::RuleViolation("declare the additional cost"));
    }
    if rule.extra_targets.as_ref().is_some_and(|extra| declared.targets().count() < usize::from(extra.min)) {
        return Err(ActionError::InvalidTarget("declare every target"));
    }
    if declared.alternative
        && (!rule.discard_random_for_mana || payment_cards(state, player, declared.hand_slot).next().is_none())
    {
        return Err(ActionError::RuleViolation("no card to discard for the alternative cost"));
    }
    Ok(())
}

fn offered(state: &GameState, player: PlayerId, facts: &Facts, rule: &CostRule, declared: &Declared, item: Item) -> bool {
    match item.what {
        What::Life(amount) => {
            matches!(rule.required.get(usize::from(item.group.wrapping_sub(REQUIRED))), Some(Pay::Life(n)) if *n == amount)
                && life_payable(state, player, amount)
        }
        What::Assignment { actor, target } => rule.extra_targets.as_ref()
            .and_then(|extra| extra.next_actor(state, player, facts, declared))
            .is_some_and(|(id, targets)| id == actor && target.is_none_or(|target| targets.contains(&target))),
        What::Target(id) => rule.extra_targets.as_ref().is_some_and(|extra| {
            let chosen: SmallVec<[u16; 8]> = declared.targets().collect();
            chosen.len() < usize::from(extra.max) && extra.candidates(state, player, facts, &chosen).contains(&id)
        }),
        What::Unit(_) | What::Artifact(_) | What::Hand(_) | What::Cemetery { .. } => {
            let offering = if item.group >= REQUIRED {
                match rule.required.get(usize::from(item.group - REQUIRED)) {
                    Some(Pay::Offer(offering)) => Some(offering),
                    _ => None,
                }
            } else {
                rule.optional.get(usize::from(item.group))
            };
            offering.is_some_and(|offering| {
                (item.group >= REQUIRED || declared.count(item.group) < usize::from(offering.max))
                    && candidates(state, player, facts, offering, declared)
                        .iter()
                        .any(|row| row.remaining > 0 && row.what == item.what)
            })
        }
    }
}

/// Pay the non-mana part of the declaration and keep its targets for the resolution.
/// The cast has been validated, so each part is still legal.
pub(crate) fn commit(state: &mut GameState, player: PlayerId, card: CardId) {
    let Some((rule, declared)) = active(state, card).map(|(rule, declared)| (rule, declared.clone())) else {
        return;
    };
    for item in &declared.items {
        let fate = if item.group >= REQUIRED {
            match rule.required.get(usize::from(item.group - REQUIRED)) {
                Some(Pay::Offer(offering)) => Some(offering.fate),
                _ => None,
            }
        } else {
            rule.optional.get(usize::from(item.group)).map(|offering| offering.fate)
        };
        match (item.what, fate) {
            (What::Life(amount), _) => {
                crate::effects::lose_avatar_life(state, player, i16::try_from(amount).unwrap_or(i16::MAX));
            }
            (What::Unit(id), Some(Fate::Sacrifice)) => {
                if let Some(index) = state.unit_index(id) {
                    state.units[index].request_sacrifice();
                }
            }
            (What::Artifact(id), _) => {
                use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, remove_artifact_at};
                if let Some(index) = state.artifacts.iter().position(|artifact| artifact.id == id) {
                    let _ = remove_artifact_at(state, index, ArtifactDestination::Cemetery, ArtifactOrder::KeepOrder);
                }
            }
            (What::Unit(id), _) => crate::effects::banish_minion(state, id, false),
            (What::Hand(card), fate) => {
                let seat = &mut state.players[usize::from(player)];
                if let Some(index) = seat.hand.iter().position(|&held| held == card) {
                    let card = seat.remove_hand_card(index);
                    if fate == Some(Fate::Banish) {
                        seat.banished.push(card);
                    } else {
                        state.put_in_cemetery(player, card);
                    }
                }
            }
            (What::Cemetery { owner, card }, _) => {
                let seat = &mut state.players[usize::from(owner)];
                if let Some(index) = seat.cemetery.iter().position(|&held| held == card) {
                    let card = seat.remove_cemetery_card(index);
                    seat.banished.push(card);
                }
            }
            (What::Target(_) | What::Assignment { .. }, _) => {}
        }
    }
    if declared.alternative {
        crate::random::discard_random_direct(state, player);
    }
    let targets: SmallVec<[u16; 8]> = declared.targets().collect();
    if rule.extra_targets.is_some() {
        let actors = declared.items.iter().filter_map(|item| match item.what {
            What::Assignment { actor, target: Some(_) } => Some(actor),
            _ => None,
        }).collect();
        state.cast_costs.locked.push(Locked { player, card, targets, actors });
    }
}

/// Copies resolve before the parent. Give each its own consumable declaration.
pub(crate) fn copy_targets(state: &mut GameState, player: PlayerId, card: CardId, selected: &[u16]) {
    let Some(mut copy) = locked(state, player, card).cloned() else { return };
    if !selected.is_empty() {
        copy.targets = SmallVec::from_slice(selected);
    }
    state.cast_costs.locked.push(copy);
}

/// Take the extra targets the latest cast of `card` declared.
pub(crate) fn take_targets(state: &mut GameState, player: PlayerId, card: CardId) -> SmallVec<[u16; 8]> {
    take_declaration(state, player, card).map_or_else(SmallVec::new, |d| d.targets)
}

pub(crate) fn take_assignments(state: &mut GameState, player: PlayerId, card: CardId) -> impl Iterator<Item = (u16, u16)> + use<> {
    take_declaration(state, player, card).into_iter().flat_map(|d| d.actors.into_iter().zip(d.targets))
}

fn take_declaration(state: &mut GameState, player: PlayerId, card: CardId) -> Option<Locked> {
    let slot = state.cast_costs.locked.iter().rposition(|locked| locked.player == player && locked.card == card)?;
    Some(state.cast_costs.locked.remove(slot))
}

// ---------------------------------------------------------------------------
// The declaration prompt.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum Change {
    Add(Item),
    Alternative,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Choice {
    action: Action,
    change: Change,
}

fn facts_of(state: &GameState, player: PlayerId, action: Action) -> Option<(Facts, CastSource)> {
    let seat = &state.players[usize::from(player)];
    let hand = |index: usize| seat.hand.get(index).map(|&card| {
        crate::catalog::equipment_rules::hand_spell(state, player, card)
    });
    let (card, caster, source, dest, target_unit) = match action {
        Action::CastMagic { hand_idx, caster_id, target_unit, .. } => {
            (hand(usize::from(hand_idx))?, caster_id, CastSource::Hand(usize::from(hand_idx)), None, target_unit)
        }
        Action::CastMagicWithX { hand_idx, caster_id, .. } => {
            (hand(usize::from(hand_idx))?, caster_id, CastSource::Hand(usize::from(hand_idx)), None, None)
        }
        Action::CastCemeteryMagic { cemetery_idx, caster_id } => {
            (state.controlled_cemetery(player).get(cemetery_idx).copied()?, caster_id, CastSource::Cemetery(cemetery_idx), None, None)
        }
        Action::CastSpell { .. }
        | Action::CastSpellFrom { .. }
        | Action::CastMinion { .. }
        | Action::CastMinionWithCaster { .. }
        | Action::CastCemeteryMinion { .. }
        | Action::CastArtifact { .. }
        | Action::CastFacingArtifact { .. }
        | Action::CastCarriedArtifact { .. }
        | Action::CastAura { .. }
        | Action::CastBorderAura { .. } => {
            let (card, source, caster, target) = crate::casting::permanent::declared_cast(state, player, action)?;
            let (dest, target_unit) = match target {
                CastTarget::Minion { dest: at, .. } | CastTarget::Artifact(at) => (Some(at), None),
                CastTarget::Magic { target_unit, .. } => (
                    match action { Action::CastSpellFrom { origin, .. } => Some(origin), _ => None }, target_unit
                ),
                _ => (None, None),
            };
            (card, caster, source, dest, target_unit)
        }
        _ => return None,
    };
    Some((Facts { card, caster: Some(caster), dest, target_unit }, source))
}

fn choice(action: Action, change: Change) -> Choice {
    Choice { action, change }
}

fn payment(choice: CostChoice) -> Action {
    Action::ChooseCost { choice }
}

/// Whether the cast completes with this declaration, tried on a copy of the game.
fn completes(state: &GameState, pending: &Pending, declared: &Declared) -> bool {
    price(state, pending, declared).is_some()
}

/// What the spell itself costs with this declaration, if the cast can finish.
fn price(state: &GameState, pending: &Pending, declared: &Declared) -> Option<u16> {
    let mut trial = state.clone();
    trial.cast_costs.pending = None;
    trial.cast_costs.declared = Some(declared.clone());
    trial.cast_costs.last_price = u16::MAX;
    crate::engine::apply_action_inner::<false, NoopRegistry>(
        &mut trial,
        pending.player,
        pending.action,
        &NoopRegistry,
        &mut Vec::new(),
    )
    .ok()?;
    Some(trial.cast_costs.last_price)
}

/// Test the cheapest reachable continuation of an ordered payment. Each
/// additional item in one offering gives the same reduction. Crossing into
/// a cemetery can add a fee, so check the best finish on both sides of it.
fn can_extend(
    state: &GameState, pending: &Pending, offering: &Offering,
    group: u8, rest: &[OfferRow], can_finish: bool,
) -> bool {
    let declared = &pending.declared;
    let charges_access = matches!(rest[0].what, What::Cemetery { .. })
        && !declared.items.iter().any(|item| matches!(item.what, What::Cemetery { .. }))
        && crate::collection::access_cost(state) != 0;
    if can_finish && !charges_access {
        return true;
    }
    let mut trial = declared.clone();
    let mut room = usize::from(offering.max) - declared.count(group);
    let mut cemetery = false;
    for row in rest.iter().filter(|row| row.remaining != 0) {
        if matches!(row.what, What::Cemetery { .. }) && !cemetery {
            if trial.items.len() > declared.items.len() && completes(state, pending, &trial) {
                return true;
            }
            cemetery = true;
        }
        let take = room.min(row.remaining);
        trial.items.extend(std::iter::repeat_n(Item { group, what: row.what }, take));
        room -= take;
        if room == 0 { break; }
    }
    completes(state, pending, &trial)
}

fn choices(state: &GameState, pending: &Pending) -> SmallVec<[Choice; 4]> {
    let mut out = SmallVec::new();
    let Some(rule) = rule_of(pending.facts.card) else { return out };
    let (player, facts, declared) = (pending.player, &pending.facts, &pending.declared);
    if !rule.required.is_empty() && !declared.items.iter().any(|item| item.group >= REQUIRED) {
        for (n, pay) in rule.required.iter().enumerate() {
            let group = REQUIRED + n as u8;
            match pay {
                Pay::Life(amount) if life_payable(state, player, *amount) => {
                    out.push(choice(payment(CostChoice::PayLife { amount: *amount }), Change::Add(Item { group, what: What::Life(*amount) })));
                }
                Pay::Life(_) => {}
                Pay::Offer(offering) => {
                    for row in candidates(state, player, facts, offering, declared) {
                        if row.remaining > 0 {
                            out.push(choice(row.action, Change::Add(Item { group, what: row.what })));
                        }
                    }
                }
            }
        }
        return out;
    }
    if let Some((actor, targets)) = rule.extra_targets.as_ref().and_then(|extra| extra.next_actor(state, player, facts, declared)) {
        for target in targets.into_iter().map(Some).chain(std::iter::once(None)) {
            let action = target.map_or(Action::ChooseEntity { entity_id: None }, |unit_id| Action::ChooseUnit { unit_id });
            let what = What::Assignment { actor, target };
            out.push(choice(action, Change::Add(Item { group: TARGETS, what })));
        }
        return out;
    }
    let price = price(state, pending, declared);
    let can_finish = price.is_some();
    for (group, offering) in rule.optional.iter().enumerate() {
        let group = group as u8;
        if declared.count(group) >= usize::from(offering.max) || (offering.max == u8::MAX && price == Some(0)) {
            continue;
        }
        // Each unordered set has one declaration path. Never skip an
        // earlier item if doing so makes that path impossible to finish.
        let all = candidates(state, player, facts, offering, declared);
        let floor = declared.items.iter().rev().find(|item| item.group == group)
            .and_then(|item| all.iter().position(|row| row.what == item.what))
            .unwrap_or(0);
        for (position, row) in all.iter().enumerate().skip(floor) {
            if row.remaining > 0 && can_extend(state, pending, offering, group, &all[position..], can_finish) {
                out.push(choice(row.action, Change::Add(Item { group, what: row.what })));
            }
        }
    }
    if let Some(extra) = rule.extra_targets.as_ref().filter(|extra| extra.domain != ExtraDomain::AboveBurrowed) {
        let chosen: SmallVec<[u16; 8]> = declared.targets().collect();
        let room = chosen.len() < usize::from(extra.max);
        for id in extra.candidates(state, player, facts, &chosen).into_iter().filter(|_| room) {
            let mut trial = declared.clone();
            trial.items.push(Item { group: TARGETS, what: What::Target(id) });
            // A declaration short of its minimum cannot cast yet; its candidates vouch for the rest.
            if trial.targets().count() < usize::from(extra.min) || completes(state, pending, &trial) {
                out.push(choice(extra.target_action(id), Change::Add(Item { group: TARGETS, what: What::Target(id) })));
            }
        }
    }
    if rule.discard_random_for_mana && !declared.alternative {
        let mut trial = declared.clone();
        trial.alternative = true;
        if completes(state, pending, &trial) {
            out.push(choice(payment(CostChoice::DiscardRandom), Change::Alternative));
        }
    }
    if can_finish {
        out.push(choice(payment(CostChoice::Finish), Change::Done));
    }
    out
}

pub(crate) fn chooser(state: &GameState) -> Option<PlayerId> {
    Some(state.cast_costs.pending.as_ref()?.chooser())
}

pub(crate) fn assigning_for(state: &GameState, player: PlayerId) -> Option<u16> {
    match state.cast_costs.pending.as_ref()?.choices(player).first()?.change {
        Change::Add(Item { what: What::Assignment { actor, .. }, .. }) => Some(actor),
        _ => None,
    }
}

pub(crate) fn source_for(state: &GameState, player: PlayerId, action: Action) -> Option<CardId> {
    let prompt = state.cast_costs.pending.as_ref()?;
    prompt.choices(player).iter().any(|choice| choice.action == action)
        .then_some(prompt.continuation_ref().facts.card)
}

pub(crate) fn offer(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    if let Some(prompt) = &state.cast_costs.pending {
        out.extend(prompt.choices(player).iter().map(|choice| choice.action));
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    state.cast_costs.pending = None;
    state.cast_costs.declared = None;
    state.cast_costs.locked.clear();
}

/// A paid or free copy has no physical hand slot. Preserve the caller's
/// validated action while collecting targets, then re-enter its prompt once.
pub(crate) fn declare_copy<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, action: Action, card: CardId, caster: u16,
    free: bool, registry: &R, trace: &mut Vec<TraceHit>,
) -> Option<Result<(), ActionError>> {
    // "For free" pays no additional costs either (Codex, For Free). It still chooses its targets.
    let owes = extra(card).is_some()
        || !free && rule_of(card).is_some_and(|rule| !rule.required.is_empty() || !rule.optional.is_empty());
    if state.cast_costs.declared.is_some() || !owes {
        return None;
    }
    let (dest, target) = match action {
        Action::CastCopiedMagic { origin, target, .. } | Action::ChooseCast { declaration: CastDeclaration::New { origin, target } } => (origin, target),
        _ => return None,
    };
    let CastTarget::Magic { target_unit, .. } = target else { return None };
    let facts = Facts { card, caster: Some(caster), dest, target_unit };
    let pending = Pending { player, action, facts, declared: Declared::new(card, None) };
    Some(advance::<TRACE, R>(state, pending, registry, trace))
}

/// Open the declaration for a cast of a card with a cost rule. `None`: not such a cast.
pub(crate) fn begin<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Option<Result<(), ActionError>> {
    if state.cast_costs.declared.is_some() || state.cast_costs.pending.is_some() {
        return None;
    }
    let (facts, source) = facts_of(state, player, action)?;
    rule_of(facts.card)?;
    // A Magic cast as a Spirit minion has a blank text box: it declares nothing.
    if matches!(action, Action::CastSpell { .. } | Action::CastSpellFrom { .. })
        && matches!(
            crate::casting::permanent::declared_cast(state, player, action),
            Some((_, _, _, CastTarget::Spirit { .. }))
        )
    {
        return None;
    }
    // During a controlled turn the offers belong to the player who decides.
    let decider = if state.turn_controlled { state.action_player() } else { player };
    if !state.policy_actions_with(decider, registry).contains(&action) {
        return Some(Err(ActionError::RuleViolation("illegal cast")));
    }
    let pending = Pending { player, action, facts, declared: Declared::new(facts.card, source.hand_slot()) };
    Some(advance::<TRACE, R>(state, pending, registry, trace))
}

/// Apply every step that needs no answer, then either ask or cast.
fn advance<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut pending: Pending,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), ActionError> {
    loop {
        let options = choices(state, &pending);
        match options.as_slice() {
            [] => return Err(ActionError::RuleViolation("the cast cannot be completed")),
            [Choice { change: Change::Done, .. }] =>
                return finish::<TRACE, R>(state, pending, registry, trace),
            [Choice { change: Change::Add(item), .. }] if item.group >= REQUIRED => {
                pending.declared.items.push(*item);
                continue;
            }
            _ => {}
        }
        let prompt = PromptFrame::open(state, pending.player, pending, options);
        state.cast_costs.pending = Some(Box::new(prompt));
        return Ok(());
    }
}

fn finish<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    pending: Pending,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), ActionError> {
    state.cast_costs.declared = Some(pending.declared);
    let result = crate::engine::apply_action_inner::<TRACE, R>(state, pending.player, pending.action, registry, trace);
    state.cast_costs.declared = None;
    result
}

/// Apply a reply to the open declaration.
pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), ActionError> {
    let prompt = state.cast_costs.pending.as_mut().ok_or(ActionError::InvalidChoice("no cost declaration pending"))?;
    if prompt.chooser() != player {
        return Err(ActionError::InvalidChoice("waiting for the caster"));
    }
    let chosen = prompt.choices(player).iter()
        .find(|choice| choice.action == action)
        .copied()
        .ok_or(ActionError::InvalidChoice("illegal cost declaration"))?;
    prompt.accept(player, &chosen).map_err(|_| "illegal cost declaration")?;
    let mut pending = state.cast_costs.pending.take().expect("accepted cost declaration").finish();
    match chosen.change {
        Change::Done => finish::<TRACE, R>(state, pending, registry, trace),
        Change::Alternative => {
            pending.declared.alternative = true;
            advance::<TRACE, R>(state, pending, registry, trace)
        }
        Change::Add(item) => {
            pending.declared.items.push(item);
            advance::<TRACE, R>(state, pending, registry, trace)
        }
    }
}
