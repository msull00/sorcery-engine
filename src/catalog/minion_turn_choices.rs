//! Minions (H–S): Genesis and end-of-turn choices and the
//! continuous rules they leave behind.

use crate::cards::{CardId, CardType, Keywords};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, DeckChoice, check_state_based_with, CemeteryCard, Activation, SearchPick};
use crate::grid::{Loc, Region, nearby_mask};
use crate::movement::forced::{ForcedMovement, Leg, Tail};
use crate::state::{GameState, PlayerId, Site, Unit};
use crate::summon::{Arrival, EntryBatch};
use crate::generated_cards::{BEAST_MINION_TYPE, MONSTER_MINION_TYPE};
use smallvec::SmallVec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
enum Frozen {
    Site(crate::ecs::site_genesis::Occurrence),
    Unit(u16),
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    entry: Option<Box<(EntryBatch, Option<Arrival>)>>,
    /// Hibernal Legion freezes, keyed by the Legion that froze them.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    frozen: Vec<(u16, Frozen)>,
    /// A copy produced by this trigger counts for all sources of the
    /// same current name under that controller, including borrowers.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    locusts_copied: Vec<(PlayerId, CardId)>,
    /// Regurgitators with a full belly and the eaten minion's power.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    bellies: Vec<(u16, i16)>,
    /// Mover of Mountains occurrences that swapped sites this turn.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    movers_used: Vec<u16>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        entry: None,
        frozen: Vec::new(),
        locusts_copied: Vec::new(),
        bellies: Vec::new(),
        movers_used: Vec::new(),
    };
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none()
            && self.entry.is_none()
            && self.frozen.is_empty()
            && self.locusts_copied.is_empty()
            && self.movers_used.is_empty()
            && self.bellies.is_empty()
    }
}

use crate::generated_rule_permissions::resolution::{
    BanishPlan, Choice, DeckOp, Outcome, PickFilter, PileAccess, Program, Reach, Subject,
};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub(crate) enum Prompt {
    /// Choose one unit for `rule`; offered as `ChooseEntity`.
    Unit { rule: &'static Choice, player: PlayerId, source: u16 },
    /// Choose a nearby location for a tapped Locusts copy; offered as `ChooseDestination`.
    Locusts { player: PlayerId, source: u16 },
    /// Choose a dead minion by cemetery owner and occurrence.
    Regurgitator { player: PlayerId, source: u16 },
    PayAccess { rule: &'static BanishPlan, player: PlayerId, cost: u8 },
    ChooseLook { player: PlayerId },
    Look { player: PlayerId, owner: PlayerId },
    ChoosePile { rule: &'static BanishPlan, player: PlayerId },
    Banish(BanishWindow),
    /// Riddle Sphinx, in order: its controller may bottom the looked-at top spell
    /// (`ChooseBottom`), the opponent may exchange the top and bottom spells
    /// (`ChooseBottom { bottom: true }` exchanges), then its controller draws (`DrawChoice`).
    Deck { player: PlayerId, remaining: &'static [DeckOp] },
}

/// Owned by the draw scheduler while reactions run. The pending entry
/// belongs to this invocation even if another minion opens a choice.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct AfterDraw {
    player: PlayerId,
    remaining: &'static [DeckOp],
    entry: Option<Box<(EntryBatch, Option<Arrival>)>>,
}

impl AfterDraw {
    pub(crate) fn cancel(self, state: &mut GameState) {
        if let Some(entry) = self.entry {
            entry.0.finish_canceled(state);
        }
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        debug_assert!(state.minion_turn_choices.entry.is_none());
        state.minion_turn_choices.entry = self.entry;
        advance_deck(state, self.player, self.remaining);
        finish_choice::<TRACE, R>(state, registry, trace);
    }
}

pub(crate) fn advance_deck(state: &mut GameState, player: PlayerId, mut remaining: &'static [DeckOp]) {
    let spells = state.players[usize::from(player)].spellbook.len();
    while let Some((next, rest)) = remaining.split_first() {
        match next {
            DeckOp::MayBottom if spells == 0 => {}
            DeckOp::OpponentMayExchange if spells < 2 => {}
            _ => {
                if *next == DeckOp::MayBottom {
                    state.players[usize::from(player)].peek_deck_top(DeckChoice::Spellbook);
                }
                open(state, Prompt::Deck { player, remaining });
                return;
            }
        }
        remaining = rest;
    }
}

fn exchange_ends(state: &mut GameState, player: PlayerId) {
    let seat = &mut state.players[usize::from(player)];
    let last = seat.spellbook.len() - 1;
    seat.spellbook.swap(0, last);
    if let Some(ends) = seat.known_deck_ends(DeckChoice::Spellbook) {
        seat.note_private_deck_order(
            DeckChoice::Spellbook,
            crate::state::KnownDeckEnds { top: ends.bottom, bottom: ends.top },
        );
    }
}

/// The lower boundary is captured once for a single search. Removing a
/// card from the visible suffix cannot expose another card underneath.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct BanishWindow {
    rule: &'static BanishPlan,
    player: PlayerId,
    owner: PlayerId,
    first: usize,
    left: u8,
}

impl BanishWindow {
    fn start(state: &mut GameState, rule: &'static BanishPlan, player: PlayerId, owner: PlayerId) {
        let first = match rule.access {
            PileAccess::SearchSpellbook => {
                crate::revelation::searched(state, player, owner);
                let len = state.players[usize::from(owner)].spellbook.len();
                len - crate::search::searchable_of(state, player, owner).len()
            }
            PileAccess::LookAtCollection => 0,
        };
        Self { rule, player, owner, first, left: rule.count.limit() }.advance(state);
    }

    fn candidates(self, state: &GameState) -> impl Iterator<Item = (usize, SearchPick)> + '_ {
        let seat = &state.players[usize::from(self.owner)];
        let cards: &[CardId] = match self.rule.access {
            PileAccess::SearchSpellbook => &seat.spellbook,
            PileAccess::LookAtCollection => &seat.collection,
        };
        cards.iter().enumerate().skip(self.first).filter_map(move |(index, &physical)| {
            let card = CardId(physical.0);
            if self.rule.eligible == PickFilter::Beasts && (card.def().cast_type() != CardType::Minion
                || crate::generated_cards::MINION_TYPES[usize::from(card.0)] & BEAST_MINION_TYPE == 0)
            {
                return None;
            }
            let pick = match self.rule.access {
                PileAccess::SearchSpellbook => SearchPick::Spellbook(card),
                PileAccess::LookAtCollection => SearchPick::Collection { owner: self.owner, index, card },
            };
            Some((index, pick))
        })
    }

    fn offer(self, state: &GameState, mut offer: impl FnMut(Action)) {
        let mut book = SmallVec::<[CardId; 8]>::new();
        for (_, pick) in self.candidates(state) {
            match pick {
                SearchPick::Spellbook(card) => book.push(card),
                _ => offer(Action::ChooseFoundCard { card: Some(pick) }),
            }
        }
        // Hide original order, copy metadata and multiplicity in a search.
        book.sort_unstable_by_key(|card| card.0);
        book.dedup();
        for card in book {
            offer(Action::ChooseFoundCard { card: Some(SearchPick::Spellbook(card)) });
        }
        if self.rule.count.allows_stop() {
            offer(Action::ChooseFoundCard { card: None });
        }
    }

    fn advance(self, state: &mut GameState) {
        if self.left > 0 && let Some(prompt) = AccessPrompt::new_if(state, Prompt::Banish(self), |actions| {
            matches!(actions.first(), Some(Action::ChooseFoundCard { card: Some(_) }))
        }) {
            state.minion_turn_choices.prompt = Some(prompt);
        } else if self.rule.access == PileAccess::SearchSpellbook {
            crate::search::shuffle(state, self.owner);
        }
    }

    fn take(mut self, state: &mut GameState, pick: Option<SearchPick>) {
        let slot = pick.and_then(|pick| self.candidates(state).find(|(_, p)| *p == pick));
        if let Some((index, _)) = slot {
            let seat = &mut state.players[usize::from(self.owner)];
            let card = match self.rule.access {
                PileAccess::SearchSpellbook => {
                    // Another pick may be requested before the final shuffle.
                    seat.forget_spellbook_order();
                    seat.spellbook.remove(index)
                }
                PileAccess::LookAtCollection => seat.collection.remove(index),
            };
            seat.banished.push(card);
            self.left -= 1;
        } else {
            self.left = 0;
        }
        self.advance(state);
    }
}

impl AccessPayload for Prompt {
    fn player(self) -> PlayerId {
        match self {
            Self::Unit { player, .. }
            | Self::Locusts { player, .. }
            | Self::Regurgitator { player, .. }
            | Self::PayAccess { player, .. }
            | Self::ChooseLook { player }
            | Self::Look { player, .. }
            | Self::ChoosePile { player, .. } => player,
            Self::Banish(window) => window.player,
            Self::Deck { player, remaining: [DeckOp::OpponentMayExchange, ..] } => 1 - player,
            Self::Deck { player, .. } => player,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if self.player() != player {
            return;
        }
        match self {
            Self::Unit { rule, source, .. } => {
                for id in unit_candidates(state, rule, player, source) {
                    offer(Action::ChooseEntity { entity_id: Some(id) });
                }
                if rule.heal_instead.is_some() {
                    offer(Action::ChooseEntity { entity_id: None });
                }
                if rule.outcome == Outcome::TransferWard {
                    for sq in warded_sites(state, source) {
                        offer(Action::ChooseDestination { dest: Loc { sq, region: Region::Surface } });
                    }
                }
            }
            Self::Locusts { source, .. } => {
                for dest in locust_locations(state, player, source) {
                    offer(Action::ChooseDestination { dest });
                }
            }
            Self::Regurgitator { player, .. } => {
                for (source, _) in crate::cemetery::dead_minions(state, player) {
                    offer(Action::ChooseCemeteryCard { card: Some(source) });
                }
            }
            Self::Deck { player, remaining: [DeckOp::Draw(_), ..] } => {
                for deck in crate::resolution::draw::mandatory_decks(state, player) {
                    offer(Action::DrawChoice { deck });
                }
            }
            Self::Deck { .. } => {
                offer(Action::ChooseBottom { bottom: false });
                offer(Action::ChooseBottom { bottom: true });
            }
            Self::PayAccess { .. } => {
                offer(Action::ChoosePayment { pay: true });
                offer(Action::ChoosePayment { pay: false });
            }
            Self::Look { .. } => offer(Action::ChooseFoundCard { card: None }),
            Self::ChooseLook { .. } | Self::ChoosePile { .. } => {
                for owner in 0..2u8 {
                    offer(Action::ChoosePlayer { player: owner });
                }
            }
            Self::Banish(window) => window.offer(state, offer),
        }
    }
}

fn units_near(state: &GameState, source: &Unit, nearby: bool) -> impl Iterator<Item = Unit> {
    let source = *source;
    let units: SmallVec<[Unit; 8]> = state
        .units
        .iter()
        .filter(|unit| {
            unit.id != source.id && unit.is_alive() && geometry::in_proximity(state, &source, unit, nearby)
        })
        .copied()
        .collect();
    units.into_iter()
}

fn unit_candidates(state: &GameState, rule: &Choice, player: PlayerId, source: u16) -> SmallVec<[u16; 8]> {
    let Some(source) = state.live_unit(source) else {
        return SmallVec::new();
    };
    units_near(state, &source, rule.reach == Reach::Nearby)
        .filter(|unit| rule.select.visible(state, &source, unit))
        .filter(|unit| match rule.select.subject() {
            Subject::TappedAlly => unit.controller == player && unit.tapped,
            Subject::AnyUnit => true,
            Subject::EnemyMinion => !unit.is_avatar && unit.controller != player,
            Subject::SpellcasterMinion => !unit.is_avatar && state.unit_keywords(unit).has(Keywords::SPELLCASTER),
            Subject::Monster => !unit.is_avatar && state.belongs_to(unit, MONSTER_MINION_TYPE),
            Subject::WoundedMinion => !unit.is_avatar && unit.is_wounded(),
            Subject::Warded => unit.ward,
        })
        .map(|unit| unit.id)
        .collect()
}

/// Warded sites nearby a Heretics of Seth.
fn warded_sites(state: &GameState, source: u16) -> SmallVec<[u8; 9]> {
    let Some(source) = state.live_unit(source) else {
        return SmallVec::new();
    };
    geometry::squares(nearby_mask(source.sq, state.edges_connected()))
        .filter(|&sq| state.sites[usize::from(sq)].is_some_and(|site| site.ward))
        .collect()
}

pub(crate) fn resolve_unit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, rule: &'static Choice, player: PlayerId, source: u16, target: u16,
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    let Some(index) = state.unit_index(target) else { return };
    let target_unit = state.units[index];
    if !target_unit.is_alive() || rule.select.ward_blocks(player, &mut state.units[index]) {
        return;
    }
    match rule.outcome {
        Outcome::Untap => crate::effects::untap_unit(state, target),
        Outcome::Damage(amount) => {
            let Some(actor) = state.live_unit(source) else { return };
            let mut ctx = EffectCtx::from_unit(&actor);
            ctx.controller = player;
            crate::damage::scripted::start_effect::<TRACE, R>(
                state, ctx, [(target, i16::from(amount))], crate::damage::scripted::Return::Caller, registry, trace,
            );
        }
        Outcome::TapAndPull => {
            state.units[index].tapped = true;
            if let Some(demon) = state.live_unit(source)
                && !geometry::units_share_location(state, &demon, &target_unit)
            {
                let step = geometry::step_onto(state, &target_unit, Loc { sq: demon.sq, region: demon.region });
                if let Some(leg) = step.and_then(|step| Leg::along(state, target, &[step])) {
                    crate::catalog::forced_travel::queue(
                        state, ForcedMovement::new(player, [leg.lure()], Tail::None),
                    );
                }
            }
        }
        Outcome::Kill => crate::effects::kill_unit_id(state, target),
        Outcome::Ward => crate::effects::grant_ward(state, target),
        Outcome::TransferWard => {
            state.units[index].ward = false;
            crate::effects::grant_ward(state, source);
        }
    }
}

fn steal_site_ward(state: &mut GameState, source: u16, sq: u8) {
    if let Some(site) = state.sites[usize::from(sq)].as_mut() {
        site.ward = false;
    }
    crate::effects::grant_ward(state, source);
}

fn locust_locations(state: &GameState, player: PlayerId, source: u16) -> SmallVec<[Loc; 9]> {
    use crate::casting::minion::{for_each_location, nearby_effect_locations};

    let mut locations = SmallVec::new();
    if let Some(index) = state.unit_index(source) {
        let unit = &state.units[index];
        let areas = nearby_effect_locations(state, player, unit.card, geometry::locations(state, unit));
        for_each_location(areas, |at| locations.push(at));
    }
    locations
}

fn summon_locust_copy(state: &mut GameState, player: PlayerId, card: CardId, dest: Loc) {
    // Copy the printing, never the archived identity of the physical Locusts.
    if let Ok(entry) = crate::summon::MinionEntry::prepare(state, CardId(card.0), player, player, dest)
        && let Some(id) = entry.as_copied_token().enter(state)
    {
        state.minion_turn_choices.locusts_copied.push((player, CardId(card.0)));
        let index = state.unit_index(id).expect("new Locusts");
        state.units[index].tapped = true;
        crate::catalog::forced_travel::queue_entry(state, id);
    }
}

pub(crate) fn banishes_from_collection(card: CardId) -> bool {
    matches!(card.genesis_program(), Some(Program::Banish(rule)) if rule.access == PileAccess::LookAtCollection)
}

/// A free or unaffordable fee needs no decision. Bind both outcomes before
/// another trigger changes the sites in play or the player's available mana.
pub(crate) fn forced_access(state: &GameState, player: PlayerId, cost: u8) -> Option<bool> {
    if cost == 0 {
        Some(true)
    } else if state.available_mana(player) < u16::from(cost) {
        Some(false)
    } else {
        None
    }
}

pub(crate) fn resolve_collection<const TRACE: bool>(
    state: &mut GameState, source: Unit, access: bool, trace: &mut Vec<TraceHit>,
) {
    let Some(Program::Banish(rule)) = source.card.genesis_program() else {
        unreachable!("declared collection banishment")
    };
    let player = source.controller;
    TraceHit::record::<TRACE>(trace, source.card, player, HookKind::Genesis);
    let prompt = if access {
        Prompt::ChoosePile { rule, player }
    } else {
        Prompt::ChooseLook { player }
    };
    open(state, prompt);
}

pub(crate) fn looked_collection(state: &GameState, viewer: PlayerId) -> Option<Vec<CardId>> {
    let Prompt::Look { player, owner } = state.minion_turn_choices.prompt.as_ref()?.payload() else {
        return None;
    };
    (viewer == player).then(|| state.players[usize::from(owner)].collection.clone())
}

fn open(state: &mut GameState, prompt: Prompt) {
    state.minion_turn_choices.prompt = Some(AccessPrompt::new(state, prompt));
}

/// Resolve or open the unit choice for a Genesis. One candidate needs no choice.
fn choose_unit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, rule: &'static Choice, player: PlayerId, source: u16,
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    let candidates = unit_candidates(state, rule, player, source);
    let sites = if rule.outcome == Outcome::TransferWard { warded_sites(state, source) } else { SmallVec::new() };
    match (candidates.as_slice(), sites.as_slice()) {
        ([], []) if rule.heal_instead.is_some() => crate::effects::gain_avatar_life(state, player, i16::from(rule.heal_instead.unwrap())),
        ([], []) => {}
        ([only], []) if rule.heal_instead.is_none() => resolve_unit::<TRACE, R>(state, rule, player, source, *only, registry, trace),
        ([], [sq]) => steal_site_ward(state, source, *sq),
        _ => open(state, Prompt::Unit { rule, player, source }),
    }
}

pub(crate) fn resolve_genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let player = ctx.controller;
    TraceHit::record::<TRACE>(trace, ctx.source_card, player, HookKind::Genesis);
    match ctx.source_card.genesis_program() {
        Some(Program::Select(rule)) => {
            state.kill_credit.record(crate::ecs::credit::Cause::Ability, ctx.source_unit, None);
            if let Some(source) = ctx.source_unit {
                choose_unit::<TRACE, R>(state, rule, player, source, registry, trace);
                crate::catalog::forced_travel::run_queued::<TRACE, R>(state, registry, trace);
            }
        }
        Some(Program::Banish(rule)) => {
            let cost = match rule.access {
                PileAccess::LookAtCollection => crate::collection::access_cost(state),
                PileAccess::SearchSpellbook => 0,
            };
            // A lone Genesis has no intervening triggers.
            let prompt = match forced_access(state, player, cost) {
                Some(true) => Prompt::ChoosePile { rule, player },
                Some(false) => Prompt::ChooseLook { player },
                None => Prompt::PayAccess { rule, player, cost },
            };
            open(state, prompt);
        }
        Some(Program::Order(ops)) => advance_deck(state, player, ops),
        _ => return false,
    }
    true
}

pub(crate) fn genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if ctx.source_card.turn_choice_rule() != Some(TurnChoiceRule::GenesisDrawPrivateSpell) {
        return false;
    }
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::Genesis);
    if let Some(id) = ctx.source_unit {
        crate::resolution::draw::private::<TRACE>(state, ctx.controller, id, 1, trace);
    }
    true
}

pub(crate) fn has_end_trigger(card: CardId) -> bool {
    card.end_reveal().is_some() || matches!(card.turn_choice_rule(), Some(TurnChoiceRule::EndTurnFreezeHere | TurnChoiceRule::EndTurnEatOrShoot | TurnChoiceRule::EndTurnCopyNearby))
}

fn eat(state: &mut GameState, regurgitator: u16, owner: PlayerId, index: usize) {
    let card = state.players[usize::from(owner)].remove_cemetery_card(index);
    state.players[usize::from(owner)].banished.push(card);
    let power = i16::from(card.def().attack.unwrap_or(0));
    state.minion_turn_choices.bellies.push((regurgitator, power));
}

/// Native end-of-turn triggers. Returns whether the card is handled here.
pub(crate) fn end_of_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if let Some(rule) = ctx.source_card.end_reveal() {
        rule.resolve::<TRACE, R>(state, ctx, HookKind::EndOfTurn, registry, trace);
        return true;
    }
    let Some(effect @ (TurnChoiceRule::EndTurnFreezeHere | TurnChoiceRule::EndTurnEatOrShoot | TurnChoiceRule::EndTurnCopyNearby)) = ctx.source_card.turn_choice_rule() else { return false };
    let Some(source) = ctx.source_unit.and_then(|id| state.live_unit(id)) else {
        return true;
    };
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::EndOfTurn);
    match effect {
        TurnChoiceRule::EndTurnFreezeHere => freeze(state, &source),
        TurnChoiceRule::EndTurnEatOrShoot => {
            if let Some(slot) = state.minion_turn_choices.bellies.iter().position(|&(id, _)| id == source.id) {
                let (_, power) = state.minion_turn_choices.bellies.remove(slot);
                crate::combat::projectile::shoot_from_unit::<TRACE, R>(
                    state, ctx.controller, &source, crate::combat::projectile::UnitShot::new(power), registry, trace,
                );
            } else {
                let candidates = {
                    let mut cards = crate::cemetery::dead_minions(state, ctx.controller);
                    (cards.next(), cards.next())
                };
                match candidates {
                    (None, _) => {}
                    (Some((card, _)), None) => eat(state, source.id, card.owner, card.index),
                    _ => open(state, Prompt::Regurgitator { player: ctx.controller, source: source.id }),
                }
            }
        }
        TurnChoiceRule::EndTurnCopyNearby => {
            if !state.minion_turn_choices.locusts_copied.contains(&(ctx.controller, source.card)) {
                let locations = locust_locations(state, ctx.controller, source.id);
                match locations.as_slice() {
                    [] => {}
                    [only] => summon_locust_copy(state, ctx.controller, source.card, *only),
                    _ => open(state, Prompt::Locusts { player: ctx.controller, source: source.id }),
                }
            }
        }
        _ => unreachable!(),
    }
    true
}

fn freeze(state: &mut GameState, legion: &Unit) {
    let mut frozen: SmallVec<[Frozen; 8]> = SmallVec::new();
    if legion.region != Region::Void
        && let Some(site) = state.sites[usize::from(legion.sq)]
    {
        frozen.push(Frozen::Site(site.into()));
    }
    for unit in &state.units {
        if unit.id != legion.id && !unit.is_avatar && geometry::units_share_location(state, legion, unit) {
            frozen.push(Frozen::Unit(unit.id));
        }
    }
    for thing in frozen {
        if !state.minion_turn_choices.frozen.iter().any(|&(id, other)| id == legion.id && other == thing) {
            state.minion_turn_choices.frozen.push((legion.id, thing));
        }
    }
    state.refresh_ongoing_effects();
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let payload = AccessPrompt::take_reply(
        &mut state.minion_turn_choices.prompt, player, action,
        "no minion choice pending", "invalid minion choice",
    )?;
    match (payload, action) {
        (Prompt::Unit { rule, player, source }, Action::ChooseEntity { entity_id: Some(target) }) => {
            if unit_candidates(state, rule, player, source).contains(&target) {
                resolve_unit::<TRACE, R>(state, rule, player, source, target, registry, trace);
                crate::catalog::forced_travel::run_queued::<TRACE, R>(state, registry, trace);
            }
        }
        (Prompt::Unit { player, rule, .. }, Action::ChooseEntity { entity_id: None }) => {
            crate::effects::gain_avatar_life(state, player, i16::from(rule.heal_instead.unwrap()));
        }
        (Prompt::Unit { source, .. }, Action::ChooseDestination { dest }) => {
            if warded_sites(state, source).contains(&dest.sq) {
                steal_site_ward(state, source, dest.sq);
            }
        }
        (Prompt::Locusts { player, source }, Action::ChooseDestination { dest }) => {
            if let Some(index) = state.unit_index(source) {
                let card = state.units[index].card;
                summon_locust_copy(state, player, card, dest);
            }
        }
        (
            Prompt::Regurgitator { source, .. },
            Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) },
        ) => eat(state, source, owner, index),
        (Prompt::PayAccess { rule, cost, .. }, Action::ChoosePayment { pay }) => {
            if pay && state.pay_mana(player, cost) {
                open(state, Prompt::ChoosePile { rule, player });
            } else {
                open(state, Prompt::ChooseLook { player });
            }
        }
        (Prompt::ChooseLook { .. }, Action::ChoosePlayer { player: owner }) => {
            if owner != player && !state.players[usize::from(owner)].collection.is_empty() {
                open(state, Prompt::Look { player, owner });
            }
        }
        (Prompt::Look { .. }, Action::ChooseFoundCard { card: None }) => {}
        (Prompt::ChoosePile { rule, player }, Action::ChoosePlayer { player: owner }) =>
            BanishWindow::start(state, rule, player, owner),
        (Prompt::Banish(window), Action::ChooseFoundCard { card }) => window.take(state, card),
        (Prompt::Deck { player, remaining: [op, rest @ ..] }, Action::ChooseBottom { bottom }) => {
            let spells = state.players[usize::from(player)].spellbook.len();
            match op {
                DeckOp::MayBottom if bottom && spells > 0 => {
                    state.players[usize::from(player)].put_deck_top_on_bottom(DeckChoice::Spellbook);
                }
                DeckOp::OpponentMayExchange if bottom && spells > 1 => exchange_ends(state, player),
                _ => {}
            }
            advance_deck(state, player, rest);
        }
        (Prompt::Deck { player, remaining: [DeckOp::Draw(n), rest @ ..] }, Action::DrawChoice { deck }) => {
            crate::resolution::draw::cards::<TRACE>(state, player, deck, usize::from(*n), trace);
            if state.phase == crate::state::Phase::Over {
                cancel(state);
                return Ok(());
            }
            if crate::resolution::draw::pending(state).is_some() {
                let entry = state.minion_turn_choices.entry.take();
                let next = AfterDraw { player, remaining: rest, entry };
                crate::resolution::draw::defer(state, crate::resolution::draw::FollowUp::Deck(next));
                return Ok(());
            }
            advance_deck(state, player, rest);
        }
        _ => unreachable!("validated minion choice"),
    }
    finish_choice::<TRACE, R>(state, registry, trace);
    Ok(())
}

fn finish_choice<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
) {
    if state.minion_turn_choices.prompt.is_none() {
        if let Some(entry) = state.minion_turn_choices.entry.take() {
            let (batch, arrival) = *entry;
            batch.after_genesis::<TRACE, R>(arrival, state, registry, trace);
        } else {
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
    }
}

pub(crate) fn defer_entry(state: &mut GameState, batch: EntryBatch, arrival: Option<Arrival>) {
    EntryBatch::append_parent(&mut state.minion_turn_choices.entry, Box::new((batch, arrival)));
}

pub(crate) fn cancel(state: &mut GameState) {
    state.minion_turn_choices.prompt = None;
    if let Some(entry) = state.minion_turn_choices.entry.take() {
        entry.0.finish_canceled(state);
    }
}

pub(crate) fn on_turn_end(state: &mut GameState) {
    let permafrost = crate::catalog::site_triggers::permafrost_mask(state);
    let effects = &mut state.minion_turn_choices;
    effects.locusts_copied.clear();
    effects.movers_used.clear();
    let units = &state.realm.units;
    effects.frozen.retain(|&(legion, thing)| {
        units.iter().any(|unit| unit.id == legion)
            || units.iter().any(|unit| {
                thing == Frozen::Unit(unit.id) && crate::catalog::site_triggers::holds_disable_in(permafrost, unit)
            })
    });
    effects.bellies.retain(|&(regurgitator, _)| units.iter().any(|unit| unit.id == regurgitator));
}

fn legion_present(state: &GameState, legion: u16) -> bool {
    state.unit_index(legion).is_some()
}

pub(crate) fn has_frozen_targets(state: &GameState) -> bool {
    !state.minion_turn_choices.frozen.is_empty()
}

pub(crate) fn minion_disables_unit(state: &GameState, unit: &Unit) -> bool {
    !unit.is_avatar
        && state
            .minion_turn_choices
            .frozen
            .iter()
            .any(|&(legion, thing)| {
                thing == Frozen::Unit(unit.id)
                    && (legion_present(state, legion) || crate::catalog::site_triggers::holds_disable(state, unit))
            })
}

pub(crate) fn site_frozen(state: &GameState, site: &Site) -> bool {
    state.minion_turn_choices.frozen.iter().any(|&(legion, thing)| {
        matches!(thing, Frozen::Site(entry) if entry.matches(site)) && legion_present(state, legion)
    })
}


fn empty_site(state: &GameState, sq: u8) -> bool {
    state.sites[usize::from(sq)].is_some_and(|site| crate::movement::site::site_can_move(state, &site))
        && crate::catalog::sites_auras::site_is_empty(state, sq)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TurnChoiceRule {
    SwapNearbyEmptySites,
    EndTurnFreezeHere,
    EndTurnCopyNearby,
    EndTurnEatOrShoot,
    GenesisDrawPrivateSpell,
}

/// Pairs of nearby empty sites a ready Mover of Mountains may swap, lower square first.
fn mover_swaps(state: &GameState, player: PlayerId, mover: &Unit) -> SmallVec<[(u8, u8); 16]> {
    let mut pairs = SmallVec::new();
    if state.active_player != player
        || mover.controller != player
        || mover.card.turn_choice_rule() != Some(TurnChoiceRule::SwapNearbyEmptySites)
        || mover.is_disabled()
        || mover.silenced
        || state.minion_turn_choices.movers_used.contains(&mover.id)
    {
        return pairs;
    }
    let empty: SmallVec<[u8; 9]> = geometry::squares(nearby_mask(mover.sq, state.edges_connected()))
        .filter(|&sq| empty_site(state, sq))
        .collect();
    for (i, &a) in empty.iter().enumerate() {
        for &b in &empty[i + 1..] {
            if crate::movement::site::swap_preserves_void(state, a, b) {
                pairs.push((a.min(b), a.max(b)));
            }
        }
    }
    pairs
}

pub(crate) fn offer_abilities(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    for mover in state.units.iter().filter(|unit| {
        unit.card.turn_choice_rule() == Some(TurnChoiceRule::SwapNearbyEmptySites)
    }) {
        for (a, b) in mover_swaps(state, player, mover) {
            out.push(Action::ActivateAbility {
                source_id: mover.id,
                ability: Activation::SwapSites { first: a, second: b },
            });
        }
    }
}

pub(crate) fn activate_ability<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
    a: u8,
    b: u8,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let index = state.unit_index(source_id).ok_or("missing unit")?;
    let mover = state.units[index];
    if !mover_swaps(state, player, &mover).contains(&(a, b)) {
        return Err("illegal site swap");
    }
    state.minion_turn_choices.movers_used.push(source_id);
    TraceHit::record::<TRACE>(trace, mover.card, player, HookKind::Activate);
    let first = state.sites[usize::from(a)].expect("validated site");
    let second = state.sites[usize::from(b)].expect("validated site");
    crate::movement::site::swap_sites::<TRACE>(state, first, second, player, trace);
    Ok(())
}
