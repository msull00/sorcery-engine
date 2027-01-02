//! Genesis zone mechanics.
//!
//! Three routines shared by the cards below:
//! - Playing a site from an effect (`sites::placement`). A played site can open its own
//!   site-Genesis prompts, so the minion's entry batch waits on the storyline until they
//!   have been answered.
//! - Searching zones for a card and summoning it (`Prompt::Find`, `Prompt::Place`).
//!   The summoned minion enters as a nested batch that resumes the summoner's
//!   batch afterwards (`EntryBatch::then_resume`).
//! - Drawing inside a Genesis continuation (`continue_entry`), which hands the
//!   remaining entry to the draw queue instead of settling early.
//!
//! Cards: Emberleaf Dryad, Reed Cord Measurer, Frontier Settlers, Adept
//! Illusionist, Brother Knight, Apostles of Thamariel and Cauldron Crones.

use smallvec::SmallVec;

use crate::cards::{CardId, CardType, Keywords};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, SearchPick, CemeteryCard, DeckChoice, check_state_based_with, Activation};
use crate::generated_cards::{ANGEL_MINION_TYPE, MINION_TYPES};
use crate::grid::{Loc, Region};
use crate::casting::minion::{effect_locations, for_each_location, nearby_effect_locations};
use crate::movement::MovePath;
use crate::sites::placement::{Anchor, SitePlay, Spot};
use crate::sites::play::{AvatarSiteAction, SiteFollowUp};
use crate::storyline::Waiting;
use crate::state::{GameState, Phase, PlayerId, Unit};
use crate::summon::{Arrival, EntryBatch, MinionEntry};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GenesisZoneRule {
    TapPlayTopSiteMoveLoseAbility,
    GenesisMaySacrificeOtherDraw { count: u8 },
    GenesisPlayTopSiteToAdjacentRubble,
    GenesisPlayOrDrawSite,
}


type Entry = Box<(EntryBatch, Option<Arrival>)>;

use crate::generated_rule_permissions::resolution::{Filter, Placement, Program, Search, SearchZone as Zone};
type FindRule = &'static Search;

fn tap_search(card: CardId) -> Option<FindRule> {
    match card.activated_program()? {
        Program::TapToFind(search) => Some(search),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum SiteRule {
    /// Play the top site of the atlas to an adjacent Rubble.
    Dryad,
    /// Play a site from hand, or draw a site.
    Reed,
    /// What this Avatar's "Tap → Play or draw a site" says, used by another unit that has the ability.
    Avatar(CardId),
}

/// A physical selection retained privately until placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Found {
    owner: PlayerId,
    zone: Zone,
    index: usize,
    card: CardId,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub(crate) enum Prompt {
    /// Choose how to play or draw a site. Offered as the Avatar site actions.
    Site { player: PlayerId, rule: SiteRule, at: u8 },
    /// Pay for access to the cemetery before looking in the spellbook.
    Access { plan: SearchPlan, cost: u8 },
    Find(SearchPlan),
    Place { plan: SearchPlan, found: Found },
    /// Cauldron Crones: sacrifice a minion here (`ChooseEntity`) or decline.
    Sacrifice { player: PlayerId, source: u16, at: Loc, count: u8 },
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// The entry batch waiting on `prompt`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    entry: Option<Entry>,
    /// A Genesis played a site and its batch does not wait for it yet.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    hold: bool,
    /// Frontier Settlers that have used their ability.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(super) settlers_spent: Vec<u16>,
    /// (Apostles, Angel) pairs: the Angel is banished when its Apostles leave the realm.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(super) angels: Vec<(u16, u16)>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        entry: None,
        hold: false,
        settlers_spent: Vec::new(),
        angels: Vec::new(),
    };
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none()
            && self.entry.is_none()
            && !self.hold
            && self.settlers_spent.is_empty()
            && self.angels.is_empty()
    }
}

fn open(state: &mut GameState, prompt: Prompt) {
    state.genesis_zones.prompt = Some(AccessPrompt::new(state, prompt));
}

// --- Site play from an effect ---

fn site_choices(state: &GameState, player: PlayerId, rule: SiteRule, at: u8) -> Vec<Action> {
    if rule == SiteRule::Dryad {
        return SitePlay::onto_rubble(state, player, at).atlas_plays(state).into_iter().map(|spot| spot.action(None)).collect();
    }
    let AvatarSiteAction { play_from_hand, draw_from_atlas } = match rule {
        SiteRule::Avatar(card) => card.avatar_site_action().unwrap_or(AvatarSiteAction { play_from_hand: false, draw_from_atlas: false }),
        _ => AvatarSiteAction { play_from_hand: true, draw_from_atlas: true },
    };
    let mut out = Vec::new();
    if play_from_hand {
        out.extend(SitePlay::anywhere(state, player).hand_plays(state, |_| true)
            .into_iter().map(|(hand_idx, spot)| spot.action(Some(hand_idx))));
        crate::sites::play::offer_collection_sites(state, player, &mut out);
    }
    if draw_from_atlas && !state.players[usize::from(player)].atlas.is_empty() && !state.has_no_atlas(player) {
        out.push(Action::AvatarDrawSite);
    }
    out
}

fn do_site_action<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    rule: SiteRule,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let played = match action {
        Action::PlayCollectionSite { sq, .. } => Some(sq),
        _ => Spot::of(action).map(|(_, spot)| spot.sq),
    };
    if let (SiteRule::Avatar(card), Some(sq)) = (rule, played)
        && let Some(earth) = crate::sites::play::earth_for_rubble(card)
    {
        // "Adjacent to you" is adjacent to the player's Avatar, whichever unit has the ability.
        let avatar = state.players[usize::from(player)].avatar_unit_id;
        state.finish_later(Waiting::Site(SiteFollowUp::Geomancer { avatar, sq, earth }));
    }
    if action == Action::AvatarDrawSite {
        crate::resolution::draw::cards::<TRACE>(state, player, DeckChoice::Atlas, 1, trace);
    } else if let Action::PlayCollectionSite { card, sq } = action {
        state.genesis_zones.hold = true;
        crate::sites::play::replace_with_collection_site::<TRACE, R>(state, player, card, sq, registry, trace);
    } else if let Some((hand_idx, spot)) = Spot::of(action) {
        state.genesis_zones.hold = true;
        spot.play::<TRACE, R>(state, player, hand_idx, registry, trace);
    }
}

fn start_site_play<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    rule: SiteRule,
    at: u8,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let choices = site_choices(state, player, rule, at);
    match choices.as_slice() {
        [] => {}
        [only] => do_site_action::<TRACE, R>(state, player, rule, *only, registry, trace),
        _ => open(state, Prompt::Site { player, rule, at }),
    }
}

// --- Entry continuation ---

/// Whether the entry batch must wait for this module before it continues.
pub(crate) fn holds(state: &GameState) -> bool {
    state.genesis_zones.prompt.is_some() || state.genesis_zones.hold
}

pub(crate) fn holds_entry(state: &GameState) -> bool {
    state.genesis_zones.hold || state.genesis_zones.entry.is_some()
}

/// Hold a batch whose Genesis opened a prompt of this module, or played a site whose own prompts
/// come before the rest of the batch.
pub(crate) fn defer_entry<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    batch: EntryBatch,
    arrival: Option<Arrival>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let entry = Box::new((batch, arrival));
    if state.genesis_zones.prompt.is_some() {
        EntryBatch::append_parent(&mut state.genesis_zones.entry, entry);
        return;
    }
    after_site::<TRACE, R>(state, Some(entry), registry, trace);
}

/// Wait for the site just played (and its Genesis prompts), then continue `entry`.
fn after_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    entry: Option<Entry>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    state.genesis_zones.hold = false;
    if let Some(entry) = entry {
        EntryBatch::wait(entry, state);
    }
    crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
}

/// Continue after a Genesis step. A draw still in flight takes the entry as a follow-up so the
/// realm does not settle before the draw triggers resolve.
fn continue_entry<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    entry: Option<Entry>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if let Some(entry) = entry {
        let (batch, arrival) = *entry;
        if crate::resolution::draw::pending(state).is_some() {
            if let Some(Arrival { id, loc }) = arrival {
                crate::resolution::draw::defer(state, crate::resolution::draw::FollowUp::Arrival { id, loc });
            }
            crate::resolution::draw::defer(state, crate::resolution::draw::FollowUp::SummonEntries(batch));
            return;
        }
        batch.after_genesis::<TRACE, R>(arrival, state, registry, trace);
    } else if crate::resolution::draw::pending(state).is_none()
        && crate::random::pending(state).is_none()
        && state.phase != Phase::Over
    {
        check_state_based_with::<TRACE, R>(state, registry, trace);
        crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
    }
}

/// Run the entry of a minion summoned by this effect, then resume the summoner's entry.
fn enter_nested<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    id: u16,
    outer: Option<Entry>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut batch = EntryBatch::default();
    batch.push(id);
    if let Some(outer) = outer {
        batch = batch.then_resume(outer);
    }
    batch.resume::<TRACE, R>(state, registry, trace);
}

// --- Searching zones ---

type Candidates = SmallVec<[Found; 12]>;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct SearchPlan {
    player: PlayerId,
    rule: FindRule,
    source: u16,
    source_card: CardId,
    at: Loc,
    searched: bool,
    cemetery: bool,
}

impl Found {
    fn pick(self) -> SearchPick {
        match self.zone {
            Zone::Hand => SearchPick::Hand(self.index),
            Zone::Cemetery => SearchPick::Cemetery(CemeteryCard { owner: self.owner, index: self.index }),
            Zone::SpellbookOnRequest | Zone::TopThenShuffle(_) => SearchPick::Spellbook(CardId(self.card.0)),
        }
    }
}

fn matches_find(rule: FindRule, source_card: CardId, card: CardId) -> bool {
    match rule.filter {
        Filter::SameName => card == source_card,
        Filter::Angel => {
            card.def().cast_type() == CardType::Minion && MINION_TYPES[usize::from(card.0)] & ANGEL_MINION_TYPE != 0
        }
        Filter::Beast { airborne, max_cost } => {
            let def = card.def();
            def.cast_type() == CardType::Minion
                && MINION_TYPES[usize::from(card.0)] & crate::generated_cards::BEAST_MINION_TYPE != 0
                && (!airborne || def.keywords.has(Keywords::AIRBORNE))
                && def.cost.is_some_and(|cost| cost <= max_cost)
        }
    }
}

/// Searchable spellbook cards with their indices. Apostles reads only the top seven spells.
fn spellbook_window(state: &GameState, player: PlayerId, rule: FindRule) -> (usize, &[CardId]) {
    let book = crate::search::searchable(state, player);
    let mut offset = state.players[usize::from(player)].spellbook.len() - book.len();
    let mut window = book;
    if let Some(limit) = rule.top().map(usize::from) && window.len() > limit {
        offset += window.len() - limit;
        window = &window[window.len() - limit..];
    }
    (offset, window)
}

impl SearchPlan {
    fn new(player: PlayerId, rule: FindRule, source: u16, source_card: CardId, at: Loc) -> Self {
        Self { player, rule, source, source_card, at, searched: rule.top().is_some(), cemetery: rule.zones.contains(&Zone::Cemetery) }
    }

    fn can_search(self, state: &GameState) -> bool {
        !self.searched && self.rule.zones.contains(&Zone::SpellbookOnRequest) && !spellbook_window(state, self.player, self.rule).1.is_empty()
    }

    fn candidates(self, state: &GameState) -> Candidates {
        let seat = &state.players[usize::from(self.player)];
        let mut out = Candidates::new();
        for &zone in self.rule.zones {
            let mut owner = self.player;
            let (offset, cards): (usize, &[CardId]) = match zone {
                Zone::Hand => (0, &seat.hand),
                Zone::Cemetery if self.cemetery => {
                    owner = state.effective_cemetery_owner(self.player);
                    (0, &state.players[usize::from(owner)].cemetery)
                }
                Zone::SpellbookOnRequest | Zone::TopThenShuffle(_) if self.searched => {
                    spellbook_window(state, self.player, self.rule)
                }
                _ => continue,
            };
            let start = out.len();
            for (index, &card) in cards.iter().enumerate() {
                if matches_find(self.rule, self.source_card, card) && !cards[..index].contains(&card) {
                    out.push(Found { owner, zone, index: offset + index, card });
                }
            }
            if matches!(zone, Zone::SpellbookOnRequest | Zone::TopThenShuffle(_)) {
                // Equal results in different hidden orders produce identical offers.
                out[start..].sort_unstable_by_key(|found| found.card.0);
            }
        }
        out
    }

    fn can_start(self, state: &GameState) -> bool {
        // Offering the search must not reveal whether a hidden card matches.
        self.can_search(state) || self.candidates(state).iter().any(|found| {
            !placements(state, self.player, self.rule, found.card, self.at).is_empty()
        })
    }

    fn begin(mut self, state: &mut GameState) {
        if self.cemetery {
            match state.cemetery_access(self.player) {
                crate::cemetery::Access::Free => {}
                crate::cemetery::Access::Offer(cost) => return open(state, Prompt::Access { plan: self, cost }),
                crate::cemetery::Access::Unavailable => self.cemetery = false,
            }
        }
        open(state, Prompt::Find(self));
    }

    fn offer(self, state: &GameState, mut offer: impl FnMut(Action)) {
        for found in self.candidates(state) {
            if !placements(state, self.player, self.rule, found.card, self.at).is_empty() {
                offer(Action::ChooseFoundCard { card: Some(found.pick()) });
            }
        }
        if self.can_search(state) {
            offer(Action::SearchSpellbook);
        }
        offer(Action::ChooseFoundCard { card: None });
    }
}

/// Where `card` may enter for `rule`. Brother Knight summons "here" and is banished when it cannot enter.
fn placements(state: &GameState, player: PlayerId, rule: FindRule, card: CardId, at: Loc) -> SmallVec<[Loc; 8]> {
    let mut out = SmallVec::new();
    if rule.summon == Placement::Here {
        out.push(at);
        return out;
    }
    let areas = if rule.summon == Placement::WithinRegion {
        nearby_effect_locations(state, player, card, [at])
    } else {
        effect_locations(state, player, card, &state.terrain_masks())
    };
    for_each_location(areas, |dest| out.push(dest));
    out
}

fn shuffle_spellbook(state: &mut GameState, player: PlayerId) {
    if !state.players[usize::from(player)].spellbook.is_empty() {
        crate::search::shuffle(state, player);
    }
}

fn take_found<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    source_card: CardId,
    found: Found,
    trace: &mut Vec<TraceHit>,
) -> Option<CardId> {
    let seat = &mut state.players[usize::from(found.owner)];
    let index = found.index;
    match found.zone {
        Zone::Hand if seat.hand.get(index) == Some(&found.card) => {
            seat.remove_hand_card(index);
        }
        Zone::Cemetery if seat.cemetery.get(index) == Some(&found.card) => {
            seat.remove_cemetery_card(index, crate::access_fee::Fee::PAID);
        }
        Zone::SpellbookOnRequest | Zone::TopThenShuffle(_) if seat.spellbook.get(index) == Some(&found.card) => {
            // Taking the last spell skips the shuffle that normally clears deck knowledge.
            seat.forget_spellbook_order();
            seat.spellbook.remove(index);
            TraceHit::record::<TRACE>(trace, found.card, player, HookKind::SearchReveal { source: source_card });
        }
        _ => return None,
    }
    Some(found.card)
}

fn enter_card(state: &mut GameState, card: CardId, owner: PlayerId, player: PlayerId, dest: Loc) -> Option<u16> {
    match MinionEntry::prepare(state, card, owner, player, dest) {
        Ok(plan) => plan.enter(state),
        Err(_) => {
            state.players[usize::from(owner)].banished.push(card);
            None
        }
    }
}

/// Take the found card out of its zone and put it into the realm. Returns the new minion.
fn summon_found<const TRACE: bool>(
    state: &mut GameState,
    plan: SearchPlan,
    found: Found,
    dest: Loc,
    trace: &mut Vec<TraceHit>,
) -> Option<u16> {
    let SearchPlan { player, source, source_card, rule, .. } = plan;
    let card = take_found::<TRACE>(state, player, source_card, found, trace)?;
    let id = enter_card(state, card, found.owner, player, dest);
    if rule.bound_to_source
        && let Some(id) = id
        && state.unit_index(source).is_some()
    {
        state.genesis_zones.angels.push((source, id));
    }
    if plan.searched {
        shuffle_spellbook(state, player);
    }
    id
}

/// Banish each Angel whose Apostles have left the realm.
pub(crate) fn reap_angels(state: &mut GameState) {
    let mut index = 0;
    while index < state.genesis_zones.angels.len() {
        let (apostles, angel) = state.genesis_zones.angels[index];
        if state.unit_index(apostles).is_some() && state.unit_index(angel).is_some() {
            index += 1;
            continue;
        }
        state.genesis_zones.angels.swap_remove(index);
        if state.unit_index(apostles).is_none() {
            crate::effects::banish_minion(state, angel, false);
        }
    }
}

// --- Cauldron Crones ---

fn sacrifices(state: &GameState, player: PlayerId, source: u16, at: Loc) -> SmallVec<[u16; 8]> {
    super::minion_entry::sacrifice_candidates(state, player, Some(source))
        .filter(|unit| unit.id != source && geometry::occupies(state, unit, at))
        .map(|unit| unit.id)
        .collect()
}

// --- Prompt ---

impl AccessPayload for Prompt {
    fn player(self) -> PlayerId {
        match self {
            Self::Site { player, .. }
            | Self::Access { plan: SearchPlan { player, .. }, .. }
            | Self::Find(SearchPlan { player, .. })
            | Self::Place { plan: SearchPlan { player, .. }, .. }
            | Self::Sacrifice { player, .. } => player,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if self.player() != player {
            return;
        }
        match self {
            Self::Site { player, rule, at } => site_choices(state, player, rule, at).into_iter().for_each(offer),
            Self::Access { .. } => {
                offer(Action::ChoosePayment { pay: true });
                offer(Action::ChoosePayment { pay: false });
            }
            Self::Find(plan) => plan.offer(state, offer),
            Self::Place { plan, found } => {
                for dest in placements(state, player, plan.rule, found.card, plan.at) {
                    offer(Action::ChooseDestination { dest });
                }
            }
            Self::Sacrifice { player, source, at, .. } => {
                for id in sacrifices(state, player, source, at) {
                    offer(Action::ChooseEntity { entity_id: Some(id) });
                }
                offer(Action::ChooseEntity { entity_id: None });
            }
        }
    }
}

pub(crate) fn has_genesis(card: CardId) -> bool {
    matches!(
        card.genesis_zone_rule(),
        Some(
            GenesisZoneRule::GenesisPlayTopSiteToAdjacentRubble
                | GenesisZoneRule::GenesisPlayOrDrawSite
                | GenesisZoneRule::GenesisMaySacrificeOtherDraw { .. }
        )
    ) || matches!(card.genesis_program(), Some(Program::Find(_)))
}

/// Shared Genesis prelude: trace, kill credit and hold reset. Returns (player, at, source).
fn begin_genesis<const TRACE: bool>(state: &mut GameState, ctx: &EffectCtx, trace: &mut Vec<TraceHit>) -> (PlayerId, Loc, u16) {
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::Genesis);
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, ctx.source_unit, None);
    state.genesis_zones.hold = false;
    (ctx.controller, Loc { sq: ctx.sq, region: ctx.region }, ctx.source_unit.unwrap_or(0))
}

pub(crate) fn emberleaf_dryad<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let (player, _, _) = begin_genesis::<TRACE>(state, ctx, trace);
    start_site_play::<TRACE, R>(state, player, SiteRule::Dryad, ctx.sq, registry, trace);
    true
}

pub(crate) fn reed_cord_measurer<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let (player, _, _) = begin_genesis::<TRACE>(state, ctx, trace);
    start_site_play::<TRACE, R>(state, player, SiteRule::Reed, ctx.sq, registry, trace);
    true
}

pub(crate) fn search_genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let source_card = ctx.source_card;
    let Some(Program::Find(rule)) = source_card.genesis_program() else { return false };
    let (player, at, source) = begin_genesis::<TRACE>(state, ctx, trace);
    let name = state.live_unit(source).map_or(source_card, |host| host.card);
    let plan = SearchPlan::new(player, rule, source, name, at);
    if plan.can_start(state) {
        plan.begin(state);
    } else if plan.searched {
        shuffle_spellbook(state, player);
    }
    true
}

pub(crate) fn cauldron_crones<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let count = match ctx.source_card.genesis_zone_rule() {
        Some(GenesisZoneRule::GenesisMaySacrificeOtherDraw { count }) => count,
        _ => return false,
    };
    let (player, at, source) = begin_genesis::<TRACE>(state, ctx, trace);
    if !sacrifices(state, player, source, at).is_empty() {
        open(state, Prompt::Sacrifice { player, source, at, count });
    }
    true
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let payload = state.genesis_zones.prompt.as_ref().ok_or("no choice pending")?.payload();
    if let (Prompt::Access { cost, .. }, Action::ChoosePayment { pay: true }) = (payload, action)
        && state.available_mana(player) < u16::from(cost)
    {
        return Err("cannot pay for cemetery access");
    }
    AccessPrompt::complete(&mut state.genesis_zones.prompt, player, action, "invalid choice")?;
    let entry = state.genesis_zones.entry.take();
    let mut entered = None;
    let mut played = false;
    match (payload, action) {
        (Prompt::Site { player, rule, .. }, action) => {
            played = action != Action::AvatarDrawSite;
            do_site_action::<TRACE, R>(state, player, rule, action, registry, trace);
        }
        (Prompt::Access { mut plan, cost }, Action::ChoosePayment { pay }) => {
            if pay {
                state.record_mana_spent(player, u16::from(cost));
            }
            plan.cemetery = pay;
            open(state, Prompt::Find(plan));
        }
        (Prompt::Find(mut plan), Action::SearchSpellbook) => {
            plan.searched = true;
            open(state, Prompt::Find(plan));
        }
        (Prompt::Find(plan), Action::ChooseFoundCard { card }) => {
            let selected = card.and_then(|pick| {
                plan.candidates(state).into_iter().find(|found| found.pick() == pick)
            });
            // Drop stale selections without losing the suspended parent entry.
            if let Some(found) = selected {
                match placements(state, player, plan.rule, found.card, plan.at).as_slice() {
                    [] => if plan.searched { shuffle_spellbook(state, player) },
                    [only] => entered = summon_found::<TRACE>(state, plan, found, *only, trace),
                    _ => open(state, Prompt::Place { plan, found }),
                }
            } else if plan.searched {
                shuffle_spellbook(state, player);
            }
        }
        (Prompt::Place { plan, found }, Action::ChooseDestination { dest }) => {
            if placements(state, player, plan.rule, found.card, plan.at).contains(&dest)
                && plan.candidates(state).contains(&found)
            {
                entered = summon_found::<TRACE>(state, plan, found, dest, trace);
            } else if plan.searched {
                shuffle_spellbook(state, player);
            }
        }
        (Prompt::Sacrifice { player, source, at, count }, Action::ChooseEntity { entity_id: Some(victim) }) => {
            if sacrifices(state, player, source, at).contains(&victim) {
                crate::effects::sacrifice_minion(state, victim);
                crate::resolution::draw::cards::<TRACE>(state, player, DeckChoice::Spellbook, usize::from(count), trace);
            }
        }
        (Prompt::Sacrifice { .. }, Action::ChooseEntity { entity_id: None }) => {}
        _ => unreachable!("validated choice"),
    }
    if state.genesis_zones.prompt.is_some() {
        if let Some(entry) = entry {
            EntryBatch::append_parent(&mut state.genesis_zones.entry, entry);
        }
    } else if let Some(id) = entered {
        enter_nested::<TRACE, R>(state, id, entry, registry, trace);
    } else if played {
        after_site::<TRACE, R>(state, entry, registry, trace);
    } else {
        continue_entry::<TRACE, R>(state, entry, registry, trace);
    }
    Ok(())
}

pub(crate) fn cancel(state: &mut GameState) {
    let effects = &mut state.genesis_zones;
    effects.prompt = None;
    effects.hold = false;
    if let Some(entry) = effects.entry.take() {
        entry.0.finish_canceled(state);
    }
}

// --- Activated abilities ---

fn can_tap(state: &GameState, unit: &Unit) -> bool {
    !unit.silenced && state.can_pay_tap_cost(unit)
}

/// Whether a minion with an Avatar's "Tap → Play or draw a site" can use it.
fn can_play_or_draw(state: &GameState, player: PlayerId, host: &Unit) -> bool {
    !host.is_avatar
        && host.controller == player
        && host.card.avatar_site_action().is_some()
        && can_tap(state, host)
        && !site_choices(state, player, SiteRule::Avatar(host.card), host.sq).is_empty()
}

/// Tap the minion, then let its controller play a site from hand or draw one.
pub(crate) fn play_or_draw<const TRACE: bool>(
    state: &mut GameState, player: PlayerId, host: Unit, trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    if !can_play_or_draw(state, player, &host) {
        return Err("illegal site ability");
    }
    state.tap(host.id);
    TraceHit::record::<TRACE>(trace, host.card, player, HookKind::Activate);
    open(state, Prompt::Site { player, rule: SiteRule::Avatar(host.card), at: host.sq });
    Ok(())
}

/// The card with the ability supplies the rule. The unit that has it supplies
/// its own name when the search is declared, even if the grant later ends.
fn tap_search_plan(state: &GameState, player: PlayerId, host: &Unit) -> Option<SearchPlan> {
    let rule = tap_search(host.card)?;
    let name = state.live_unit(host.id)?.card;
    let at = Loc { sq: host.sq, region: host.region };
    let plan = SearchPlan::new(player, rule, host.id, name, at);
    (can_tap(state, host) && state.next_id != 0 && plan.can_start(state)).then_some(plan)
}

/// Whether the unit has the Frontier Settlers' ability.
pub(crate) fn settles(unit: &Unit) -> bool {
    unit.card.genesis_zone_rule() == Some(GenesisZoneRule::TapPlayTopSiteMoveLoseAbility)
}

fn settlers_public_ready(state: &GameState, player: PlayerId, unit: &Unit) -> bool {
    if unit.controller != player
        || !settles(unit)
        || !can_tap(state, unit)
        || state.genesis_zones.settlers_spent.contains(&unit.id)
        || state.players[usize::from(player)].atlas.is_empty()
        || state.has_no_atlas(player)
    {
        return false;
    }
    SitePlay::adjacent_to(state, player, Anchor::Unit(*unit)).has_room()
}

fn settlers_plays(state: &GameState, player: PlayerId, unit: &Unit) -> Vec<Activation> {
    if !settlers_public_ready(state, player, unit) {
        return Vec::new();
    }
    SitePlay::adjacent_to(state, player, Anchor::Unit(*unit)).atlas_plays(state).into_iter()
        .map(Spot::activation)
        .collect()
}

pub(crate) fn reveal_unplayable_settlers<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    unit: Unit,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    if state.active_player != player || state.phase != Phase::Main || state.has_pending_response() {
        return Err("atlas reveal unavailable");
    }
    if !settlers_public_ready(state, player, &unit) || !settlers_plays(state, player, &unit).is_empty() {
        return Err("atlas reveal unavailable");
    }
    state.tap(unit.id);
    state.genesis_zones.settlers_spent.push(unit.id);
    TraceHit::record::<TRACE>(trace, unit.card, player, HookKind::Activate);
    let revealed = state.players[usize::from(player)].reveal_atlas_top();
    TraceHit::record::<TRACE>(trace, revealed, player, HookKind::AtlasReveal);
    Ok(())
}

pub(crate) fn offer_abilities(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    for unit in &state.units {
        offer_host(state, player, unit, out);
    }
}

pub(crate) fn offer_host(state: &GameState, player: PlayerId, unit: &Unit, out: &mut Vec<Action>) {
    if state.active_player != player || state.phase != Phase::Main || unit.controller != player {
        return;
    }
    if can_play_or_draw(state, player, unit) {
        out.push(Action::activate(unit.id, Activation::PlayOrDrawSite));
    }
    if tap_search_plan(state, player, unit).is_some() {
        out.push(Action::activate(unit.id, Activation::Search));
    }
    if settlers_public_ready(state, player, unit) {
        let plays = settlers_plays(state, player, unit);
        if plays.is_empty() {
            out.push(Action::activate(unit.id, Activation::RevealAtlas));
        } else {
            out.extend(plays.into_iter().map(|ability| Action::activate(unit.id, ability)));
        }
    }
}

pub(crate) fn activate_ability<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    unit: Unit,
    ability: Activation,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let mut offered = Vec::new();
    offer_host(state, player, &unit, &mut offered);
    if !offered.contains(&Action::activate(unit.id, ability)) {
        return Err("illegal ability");
    }
    let search = (ability == Activation::Search).then(|| tap_search_plan(state, player, &unit)).flatten();
    state.tap(unit.id);
    TraceHit::record::<TRACE>(trace, unit.card, player, HookKind::Activate);
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(unit.id), None);
    if let Some(plan) = search {
        plan.begin(state);
        return Ok(());
    }
    // Reveal and play the topmost site. The Settlers move there afterwards and lose the ability.
    let spot = Spot::of_activation(ability).expect("offered atlas placement");
    state.genesis_zones.settlers_spent.push(unit.id);
    let revealed = state.players[usize::from(player)].reveal_atlas_top();
    TraceHit::record::<TRACE>(trace, revealed, player, HookKind::AtlasReveal);
    state.finish_later(Waiting::Site(SiteFollowUp::SettlersEntry { unit: unit.id, sq: spot.sq }));
    spot.play::<TRACE, R>(state, player, None, registry, trace);
    crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
    Ok(())
}

/// The site is in play and its Genesis has resolved: the Settlers move there.
pub(crate) fn settlers_arrive<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    unit: u16,
    sq: u8,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(index) = state.unit_index(unit) else { return };
    if state.units[index].sq != sq
        && let Some(path) = MovePath::from_steps(&[Loc { sq, region: Region::Surface }])
    {
        crate::movement::walk::<TRACE, R>(state, unit, path, registry, trace);
    }
}

#[cfg(test)]
#[test]
fn varied_search_window_and_hand_access_are_independent() {
    use crate::engine::{DeckSpec, create_game};
    let card = |name| crate::cards::card_by_name(name).unwrap();
    let deck = || DeckSpec { avatar: card("Sorcerer"), atlas: vec![], spellbook: vec![], collection: vec![] };
    let mut state = create_game([deck(), deck()], 1);
    let source = card("Foot Soldier");
    state.players[0].hand = vec![source];
    state.players[0].spellbook = vec![source, card("Bosk Troll")].into();
    const BOOK: Search = Search {
        zones: &[Zone::TopThenShuffle(1)], filter: Filter::SameName,
        summon: Placement::Here, bound_to_source: false,
    };
    const TWO: Search = Search { zones: &[Zone::TopThenShuffle(2)], ..BOOK };
    const WITH_HAND: Search = Search { zones: &[Zone::Hand, Zone::TopThenShuffle(1)], ..BOOK };
    let candidates = |rule: FindRule| SearchPlan::new(0, rule, 0, source, Loc { sq: 0, region: Region::Surface }).candidates(&state);
    assert!(candidates(&BOOK).is_empty());
    assert_eq!(candidates(&TWO)[0].zone, Zone::TopThenShuffle(2));
    assert_eq!(candidates(&WITH_HAND)[0].zone, Zone::Hand);
    const ONLY_HAND: Search = Search { zones: &[Zone::Hand], ..BOOK };
    let hand = SearchPlan::new(0, &ONLY_HAND, 0, source, Loc { sq: 0, region: Region::Surface });
    let mut offers = vec![];
    hand.offer(&state, |a| offers.push(a));
    assert_eq!(offers, [
        Action::ChooseFoundCard { card: Some(SearchPick::Hand(0)) },
        Action::ChooseFoundCard { card: None },
    ]);
}
