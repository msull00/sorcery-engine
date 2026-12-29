//! Genesis zone mechanics.
//!
//! Three routines shared by the cards below:
//! - Playing a site from an effect (`play_site`). A played site can open its own
//!   site-Genesis prompts, so the minion's entry batch is parked on
//!   `SiteFollowUp::TriggeredEntry` until `finish_site_play` has cleared them.
//! - Searching zones for a card and summoning it (`Prompt::Find`, `Prompt::Place`).
//!   The summoned minion enters as a nested batch that resumes the summoner's
//!   batch afterwards (`EntryBatch::then_resume`).
//! - Drawing inside a Genesis continuation (`continue_entry`), which hands the
//!   remaining entry to the draw queue instead of settling early.
//!
//! Cards: Emberleaf Dryad, Reed Cord Measurer, Frontier Settlers, Adept
//! Illusionist, Brother Knight, Apostles of Thamariel and Cauldron Crones.

use crate::generated_rule_permissions::SitePlacement;
use smallvec::SmallVec;

use crate::cards::{CardId, CardType, Keywords};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, SearchPick, CemeteryCard, PullApartSource, DeckChoice, check_state_based_with, Activation};
use crate::generated_cards::{ANGEL_MINION_TYPE, MINION_TYPES};
use crate::grid::{Loc, Region, adjacent_area, bit, nearby_mask};
use crate::casting::minion::{REGIONS, effect_locations};
use crate::movement::MovePath;
use crate::catalog::rift::{RiftDirection, RiftShift};
use crate::sites::play::{SiteFollowUp, is_mirror};
use crate::state::{GameState, Phase, PlayerId, Site, Unit};
use crate::summon::{Arrival, EntryBatch, MinionEntry, order_banishes};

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
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum SiteRule {
    /// Play the top site of the atlas to an adjacent Rubble.
    Dryad,
    /// Play a site from hand, or draw a site.
    Reed,
}

/// A physical selection retained privately until placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Found {
    owner: PlayerId,
    zone: Zone,
    index: usize,
    card: CardId,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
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

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Parked {
    entry: Entry,
    saved: Option<SiteFollowUp>,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// The entry batch waiting on `prompt`.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    entry: Option<Entry>,
    /// The entry batch waiting on the prompts of a site its Genesis played.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    parked: Option<Parked>,
    /// A Genesis played a site and its batch has not parked yet.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    hold: bool,
    /// Frontier Settlers that have used their ability.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    settlers_spent: Vec<u16>,
    /// (Apostles, Angel) pairs: the Angel is banished when its Apostles leave the realm.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    angels: Vec<(u16, u16)>,
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none()
            && self.entry.is_none()
            && self.parked.is_none()
            && !self.hold
            && self.settlers_spent.is_empty()
            && self.angels.is_empty()
    }
}

fn open(state: &mut GameState, prompt: Prompt) {
    state.genesis_zones.prompt = Some(AccessPrompt::new(state, prompt));
}

// --- Site play from an effect ---

/// The Avatar used to quote hand placements. It stays usable when tapped, because the effect
/// does not need the Avatar's own site action.
pub(crate) fn quoting_avatar(state: &GameState, player: PlayerId) -> Option<Unit> {
    let mut avatar = *state.avatar_of(player)?;
    avatar.tapped = false;
    avatar.silenced = false;
    avatar.disabled = false;
    avatar.court_disabled = false;
    avatar.location_disabled = false;
    avatar.cage_disabled = false;
    Some(avatar)
}

/// Squares a Mirror Realm played from the atlas can copy: nearby sites that could sit at `sq`.
pub(crate) fn atlas_mirror_sources(state: &GameState, sq: u8) -> impl Iterator<Item = u8> + '_ {
    let nearby = nearby_mask(sq, state.edges_connected()) & !bit(sq);
    geometry::squares(nearby).filter(move |&source| {
        state.sites[usize::from(source)].is_some_and(|site| {
            crate::sites::play::preserves_void(state, site.card, sq)
        })
    })
}

/// Squares next to `at` the top site of the atlas may be played to: Rubble, and voids when
/// `voids` is set. A Mirror Realm on top is offered once per nearby site it can copy.
fn atlas_plays(state: &GameState, player: PlayerId, at: u8, voids: bool) -> Vec<Action> {
    let mut out = Vec::new();
    let Some(&top) = state.players[usize::from(player)].atlas.last() else { return out };
    if state.has_no_atlas(player) || top.def().card_type != CardType::Site {
        return out;
    }
    let area = adjacent_area(at, state.edges_connected());
    for sq in geometry::squares(area) {
        let open = match state.sites[usize::from(sq)] {
            Some(site) => site.replaceable_rubble(),
            None => voids,
        };
        if !open
            || crate::catalog::site_modifiers::salt_the_earth_blocks_site_play(state, sq)
            || (!is_mirror(top) && !crate::sites::play::preserves_void(state, top, sq))
        {
            continue;
        }
        if is_mirror(top) {
            out.extend(atlas_mirror_sources(state, sq).map(|source_sq| Action::PlaySiteCopy {
                hand_idx: None,
                sq,
                source_sq,
            }));
        } else {
            out.push(Action::AvatarPlayAtlasSite { sq });
        }
    }
    out
}

/// Seams next to `unit` where the top site of the atlas can go: a Rift Valley, or a Mirror Realm
/// that copies one.
fn atlas_rifts(state: &GameState, player: PlayerId, unit: &Unit) -> Vec<Activation> {
    let area = adjacent_area(unit.sq, state.edges_connected());
    match state.players[usize::from(player)].atlas.last() {
        Some(&top) if is_mirror(top) => crate::sites::play::mirror_shifts_in(state, area, Some(*unit))
            .flat_map(|(sq, direction, sources)| geometry::squares(sources).map(move |source| {
                Activation::PlayAtlasInRift { sq, direction, copy_from: Some(source) }
            }))
            .collect(),
        Some(top) if top.placement() == Some(SitePlacement::OpenRift) => crate::catalog::rift::legal_shifts(state, area, Some(*unit))
            .map(|(sq, direction)| Activation::PlayAtlasInRift { sq, direction, copy_from: None })
            .collect(),
        _ => Vec::new(),
    }
}

fn site_choices(state: &GameState, player: PlayerId, rule: SiteRule, at: u8) -> Vec<Action> {
    if rule == SiteRule::Dryad {
        return atlas_plays(state, player, at, false);
    }
    let mut out = Vec::new();
    let seat = &state.players[usize::from(player)];
    if let Some(avatar) = quoting_avatar(state, player) {
        let ordinary = state.legal_site_mask(player);
        for (index, &card) in seat.hand.iter().enumerate() {
            if card.def().card_type != CardType::Site || seat.hand[..index].contains(&card) {
                continue;
            }
            let hand_idx = index as u8;
            if is_mirror(card) {
                crate::sites::play::offer_mirror_plays(state, player, &avatar, Some(hand_idx), ordinary, &mut out);
                continue;
            }
            if card.placement() == Some(SitePlacement::OpenRift) {
                crate::sites::play::offer_rift_plays(state, player, &avatar, Some(hand_idx), &mut out);
            }
            let squares = crate::sites::play::hand_site_squares(state, player, &avatar, card, ordinary);
            out.extend(geometry::squares(squares).map(|sq| Action::AvatarPlaySite { hand_idx, sq }));
        }
    }
    if !seat.atlas.is_empty() && !state.has_no_atlas(player) {
        out.push(Action::AvatarDrawSite);
    }
    out
}

/// Play a site from hand or from the top of the atlas, shifting a row first for a Rift Valley
/// and copying a nearby site for a Mirror Realm. The caller finishes the site play.
pub(crate) fn play_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let (hand_idx, sq, rift, mirror) = match action {
        Action::AvatarPlaySite { hand_idx, sq } => (Some(hand_idx), sq, None, None),
        Action::AvatarPlayAtlasSite { sq } => (None, sq, None, None),
        Action::PullApart { source: PullApartSource::Site { hand_idx, copy_from }, sq, direction } =>
            (hand_idx, sq, Some(direction), copy_from),
        Action::PlaySiteCopy { hand_idx, sq, source_sq } => (hand_idx, sq, None, Some(source_sq)),
        _ => return,
    };
    let seat = usize::from(player);
    let card = match hand_idx {
        Some(index) => state.players[seat].hand[usize::from(index)],
        None => *state.players[seat].atlas.last().expect("offered atlas site"),
    };
    let mut site = Site::played(card, player, sq);
    if let Some(source_sq) = mirror {
        let source = state.sites[usize::from(source_sq)].expect("offered Mirror Realm source");
        site = crate::sites::play::mirror_copy(card, player, sq, source);
        TraceHit::record::<TRACE>(trace, site.card, player, HookKind::SiteCopy);
    }
    let shift = rift.map(|direction: RiftDirection| RiftShift::plan(state, sq, direction).expect("offered Rift Valley shift"));
    match hand_idx {
        Some(index) => crate::sites::play::take_site_from_hand(&mut state.players[seat], usize::from(index), &site),
        None => {
            let (_, known) = state.players[seat].take_atlas_top().expect("offered atlas site");
            if site.face_down.is_some() {
                site.trap_revealed = known;
            }
        }
    }
    if let Some(shift) = shift {
        shift.apply::<TRACE>(state, player, trace);
    }
    crate::sites::play::install_site::<TRACE, R>(state, site, false, registry, trace);
    crate::catalog::equipment_rules::on_card_played_for_throne(state, player, card);
}

fn do_site_action<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if action == Action::AvatarDrawSite {
        crate::resolution::draw::cards::<TRACE>(state, player, DeckChoice::Atlas, 1, trace);
    } else {
        state.genesis_zones.hold = true;
        play_site::<TRACE, R>(state, player, action, registry, trace);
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
        [only] => do_site_action::<TRACE, R>(state, player, *only, registry, trace),
        _ => open(state, Prompt::Site { player, rule, at }),
    }
}

// --- Entry continuation ---

/// Whether the entry batch must wait for this module before it continues.
pub(crate) fn holds(state: &GameState) -> bool {
    state.genesis_zones.prompt.is_some() || state.genesis_zones.hold
}

/// Park a batch whose Genesis opened a prompt of this module, or played a site whose own prompts
/// must clear before the batch continues.
pub(crate) fn defer_entry<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    batch: EntryBatch,
    arrival: Option<Arrival>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let entry = Box::new((batch, arrival));
    if state.genesis_zones.prompt.is_some() {
        debug_assert!(state.genesis_zones.entry.is_none());
        state.genesis_zones.entry = Some(entry);
        return;
    }
    park::<TRACE, R>(state, Some(entry), registry, trace);
}

/// Wait for the site just played (and its Genesis prompts), then continue `entry`.
fn park<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    entry: Option<Entry>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    state.genesis_zones.hold = false;
    if let Some(entry) = entry {
        debug_assert!(state.genesis_zones.parked.is_none());
        let saved = state.site_follow_up.take();
        state.genesis_zones.parked = Some(Parked { entry, saved });
        state.site_follow_up = Some(SiteFollowUp::TriggeredEntry);
    }
    crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
}

/// `finish_site_play` found no pending prompt: continue the parked entry.
pub(crate) fn resume_parked<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(Parked { entry, saved }) = state.genesis_zones.parked.take() else { return };
    state.site_follow_up = saved;
    continue_entry::<TRACE, R>(state, Some(entry), registry, trace);
    if state.site_follow_up.is_some() {
        crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
    }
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
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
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
    let allowed = effect_locations(state, player, card, &state.terrain_masks());
    let nearby = nearby_mask(at.sq, state.edges_connected());
    for region in REGIONS {
        if rule.summon == Placement::WithinRegion && region != at.region {
            continue;
        }
        let mut squares = allowed[region as usize];
        if rule.summon == Placement::WithinRegion {
            squares &= nearby;
        }
        out.extend(geometry::squares(squares).map(|sq| Loc { sq, region }));
    }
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
            seat.remove_cemetery_card(index);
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
    let blocked = order_banishes(state, dest);
    match MinionEntry::prepare(state, card, owner, player, dest) {
        Ok(plan) => plan.enter(state, blocked),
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
    state
        .units
        .iter()
        .filter(|unit| {
            unit.id != source
                && !unit.is_avatar
                && !unit.marked_for_death
                && unit.controller == player
                && geometry::occupies(state, unit, at)
        })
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
    let plan = SearchPlan::new(player, rule, source, source_card, at);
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
        (Prompt::Site { player, .. }, action) => {
            played = action != Action::AvatarDrawSite;
            do_site_action::<TRACE, R>(state, player, action, registry, trace);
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
        state.genesis_zones.entry = entry;
    } else if let Some(id) = entered {
        enter_nested::<TRACE, R>(state, id, entry, registry, trace);
    } else if played {
        park::<TRACE, R>(state, entry, registry, trace);
    } else {
        continue_entry::<TRACE, R>(state, entry, registry, trace);
    }
    Ok(())
}

pub(crate) fn cancel(state: &mut GameState) {
    let effects = &mut state.genesis_zones;
    effects.prompt = None;
    effects.hold = false;
    let entry = effects.entry.take();
    let parked = effects.parked.take();
    for entry in entry.into_iter().chain(parked.map(|parked| parked.entry)) {
        entry.0.finish_canceled(state);
    }
}

// --- Activated abilities ---

fn can_tap(state: &GameState, unit: &Unit) -> bool {
    !unit.tapped
        && !unit.silenced
        && !unit.is_disabled()
        && (unit.entered_turn != state.turn || state.unit_keywords(unit).has(Keywords::CHARGE))
}

/// Whether a minion with an Avatar's "Tap → Play or draw a site" can use it (Vivien the Enchantress).
pub(crate) fn can_use_borrowed_site_ability(state: &GameState, player: PlayerId, host: &Unit) -> bool {
    host.card.avatar_site_action().is_some_and(|action| action.play_from_hand && action.draw_from_atlas)
        && can_tap(state, host)
        && !site_choices(state, player, SiteRule::Reed, host.sq).is_empty()
}

/// Tap the minion, then let its controller play a site from hand or draw one.
pub(crate) fn borrowed_site_ability<const TRACE: bool>(
    state: &mut GameState, player: PlayerId, id: u16, card: CardId, trace: &mut Vec<TraceHit>,
) {
    let Some(slot) = state.unit_index(id) else { return };
    state.units[slot].tapped = true;
    state.units[slot].interact();
    TraceHit::record::<TRACE>(trace, card, player, HookKind::Activate);
    let at = state.units[slot].sq;
    open(state, Prompt::Site { player, rule: SiteRule::Reed, at });
}

/// The unit pays the tap cost. The definition supplies the name to search
/// for and remains bound through a later change of mask or controller.
fn search_source(state: &GameState, unit: &Unit) -> Option<(CardId, FindRule)> {
    if let Some(rule) = tap_search(unit.card) {
        return Some((unit.card, rule));
    }
    if !crate::abilities_layer::may_borrow(state, unit) {
        return None;
    }
    crate::abilities_layer::granted(state, unit).into_iter()
        .find_map(|card| tap_search(card).map(|rule| (card, rule)))
}

fn tap_search_ready(state: &GameState, player: PlayerId, unit: &Unit) -> bool {
    let at = Loc { sq: unit.sq, region: unit.region };
    let Some((definition, rule)) = search_source(state, unit) else { return false };
    unit.controller == player
        && can_tap(state, unit)
        && state.remaining_unit_slots() != 0
        && SearchPlan::new(player, rule, unit.id, definition, at).can_start(state)
}

fn settlers_public_ready(state: &GameState, player: PlayerId, unit: &Unit) -> bool {
    if unit.controller != player
        || unit.card.genesis_zone_rule() != Some(GenesisZoneRule::TapPlayTopSiteMoveLoseAbility)
        || !can_tap(state, unit)
        || state.genesis_zones.settlers_spent.contains(&unit.id)
        || state.players[usize::from(player)].atlas.is_empty()
        || state.has_no_atlas(player)
    {
        return false;
    }
    let area = adjacent_area(unit.sq, state.edges_connected());
    geometry::squares(area).any(|sq| {
        let open = match state.sites[usize::from(sq)] {
            Some(site) => site.replaceable_rubble(),
            None => true,
        };
        open && !crate::catalog::site_modifiers::salt_the_earth_blocks_site_play(state, sq)
    }) || crate::catalog::rift::legal_shifts(state, area, Some(*unit)).next().is_some()
}

fn settlers_plays(state: &GameState, player: PlayerId, unit: &Unit) -> Vec<Activation> {
    let mut out = Vec::new();
    if !settlers_public_ready(state, player, unit) {
        return out;
    }
    for action in atlas_plays(state, player, unit.sq, true) {
        match action {
            Action::AvatarPlayAtlasSite { sq } => out.push(Activation::PlayAtlas { sq, copy_from: None }),
            Action::PlaySiteCopy { sq, source_sq, .. } => {
                out.push(Activation::PlayAtlas { sq, copy_from: Some(source_sq) });
            }
            _ => {}
        }
    }
    out.extend(atlas_rifts(state, player, unit));
    out
}

pub(crate) fn reveal_unplayable_settlers<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    if state.active_player != player || state.phase != Phase::Main || state.has_pending_response() {
        return Err("atlas reveal unavailable");
    }
    let index = state.unit_index(source_id).ok_or("atlas reveal unavailable")?;
    let unit = state.units[index];
    if !settlers_public_ready(state, player, &unit) || !settlers_plays(state, player, &unit).is_empty() {
        return Err("atlas reveal unavailable");
    }
    state.units[index].tapped = true;
    state.units[index].interact();
    state.genesis_zones.settlers_spent.push(source_id);
    TraceHit::record::<TRACE>(trace, unit.card, player, HookKind::Activate);
    let revealed = state.players[usize::from(player)].reveal_atlas_top();
    TraceHit::record::<TRACE>(trace, revealed, player, HookKind::AtlasReveal);
    Ok(())
}

pub(crate) fn offer_abilities(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    if state.active_player != player || state.phase != Phase::Main {
        return;
    }
    for unit in state.units.iter().filter(|unit| unit.controller == player) {
        if tap_search_ready(state, player, unit) {
            out.push(Action::ActivateAbility { source_id: unit.id, ability: Activation::Search });
        }
        if settlers_public_ready(state, player, unit) {
            let plays = settlers_plays(state, player, unit);
            if plays.is_empty() {
                out.push(Action::ActivateAbility {
                    source_id: unit.id,
                    ability: Activation::RevealAtlas,
                });
            } else {
                out.extend(plays.into_iter().map(|ability| Action::ActivateAbility { source_id: unit.id, ability }));
            }
        }
    }
}

pub(crate) fn activate_ability<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
    ability: Activation,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let index = state.unit_index(source_id).ok_or("missing unit")?;
    let unit = state.units[index];
    let action = Action::ActivateAbility { source_id, ability };
    let mut offered = Vec::new();
    offer_abilities(state, player, &mut offered);
    if !offered.contains(&action) {
        return Err("illegal ability");
    }
    let search = if ability == Activation::Search {
        Some(search_source(state, &unit).ok_or("search no longer available")?)
    } else {
        None
    };
    state.units[index].tapped = true;
    state.units[index].interact();
    TraceHit::record::<TRACE>(trace, search.map_or(unit.card, |(definition, _)| definition), player, HookKind::Activate);
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(source_id), None);
    if let Some((source_card, rule)) = search {
        let at = Loc { sq: unit.sq, region: unit.region };
        SearchPlan::new(player, rule, source_id, source_card, at).begin(state);
        return Ok(());
    }
    // Reveal and play the topmost site. The Settlers move there afterwards and lose the ability.
    let (sq, play) = match ability {
        Activation::PlayAtlas { sq, copy_from: Some(source_sq) } => (sq, Action::PlaySiteCopy { hand_idx: None, sq, source_sq }),
        Activation::PlayAtlas { sq, copy_from: None } => (sq, Action::AvatarPlayAtlasSite { sq }),
        Activation::PlayAtlasInRift { sq, direction, copy_from } => {
            let source = PullApartSource::Site { hand_idx: None, copy_from };
            (sq, Action::PullApart { source, sq, direction })
        }
        _ => unreachable!("offered atlas placement"),
    };
    state.genesis_zones.settlers_spent.push(source_id);
    let revealed = state.players[usize::from(player)].reveal_atlas_top();
    TraceHit::record::<TRACE>(trace, revealed, player, HookKind::AtlasReveal);
    state.site_follow_up = Some(SiteFollowUp::SettlersEntry { unit: source_id, sq });
    play_site::<TRACE, R>(state, player, play, registry, trace);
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
