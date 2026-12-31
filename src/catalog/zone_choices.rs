//! Deck looks and searches, hand and cemetery
//! effects, Scorched Earth, and the as-if-adjacent movement links.

use super::selection::squares;
use crate::game::ActionError;
use crate::engine::HandChoice;
use smallvec::SmallVec;

use crate::cards::{CardId, CardType, Keywords, Rarity};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry;
use crate::ecs::identity::transform_from_zone;
use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, dispel_aura, remove_artifact_at};
use crate::ecs::site_genesis::Occurrence;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, DeckChoice, check_state_based_with, CemeteryCard, SiteTarget, SacrificeKind, ChoicePurpose};
use crate::generated_cards::MORTAL_MINION_TYPE;
use crate::grid::{Loc, TerrainMasks, Region, adjacent_mask, bit};
use crate::movement::forced::{ForcedMovement, Leg, Tail};
use crate::state::{GameFormat, GameState, KnownDeckEnds, Phase, PlayerId, Unit};

use crate::generated_rule_permissions::{
    AdjacentPull, PullSite, PullSubject, SelectionDecision, ZoneAction, ZoneContinuation, ZonePlan,
};
use crate::generated_rule_permissions::delayed::{SearchFilter, Sleeper};

/// A movement link: units move between any two of its squares as if they were adjacent.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
enum Link {
    Portal(Occurrence, Occurrence),
    Contiguous { source: Occurrence, water: bool, controller: PlayerId },
}

impl Link {
    /// The choices identify sites. Moving or replacing a site, or changing
    /// what connects it, can change the available steps later in the turn.
    fn squares(self, state: &GameState, player: PlayerId, terrain: TerrainMasks) -> u32 {
        match self {
            Self::Portal(a, b) => match (a.find(state), b.find(state)) {
                (Some(a), Some(b)) => bit(a.sq) | bit(b.sq),
                _ => 0,
            },
            Self::Contiguous { source, controller, water } if controller == player => {
                let Some(site) = source.find(state) else { return 0 };
                // Gnome Hollows can bar entry without splitting the chosen span or body.
                // Recover the site's current terrain only for connectivity.
                let board = if terrain.three_power_entry_bans & !(terrain.land | terrain.water) != 0 {
                    state.terrain_without_burrowing()
                } else {
                    terrain
                };
                let sites = if water { board.water } else { board.land };
                // Jussi Puffins can cross an edge without connecting the sites.
                crate::grid::connected_sites(sites, bit(site.sq), state.edges_connected())
            }
            _ => 0,
        }
    }
}

/// Resolution state for the cards in this module.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// Paid physical card held until the prompts finish.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    physical: Option<(CardId, PlayerId)>,
    /// Choices made so far by the open prompt: (value, aux).
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    picks: Vec<(u16, i16)>,
    /// Links that last until the end of the turn.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    links: Vec<Link>,
    /// Minions held disabled by Bind Evil until an adjacent Spellcaster releases them.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(super) bound: Vec<u16>,
    /// Effects waiting for the start of their caster's next turn.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    starts: Vec<StartEffect>,
    /// The open prompt belongs to a start-of-turn trigger, whose caller settles afterwards.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    turn_start: bool,
    /// A pull interrupted by the damage recipient's death.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pull_after_damage: Option<EffectCtx>,
    /// A spell's draw, held until the pulled unit has been hunted.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    draw_after_pursuit: Option<EffectCtx>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        physical: None,
        picks: Vec::new(),
        links: Vec::new(),
        bound: Vec::new(),
        starts: Vec::new(),
        turn_start: false,
        pull_after_damage: None,
        draw_after_pursuit: None,
    };
}

/// An effect that acts on a minion at the start of its caster's next turn.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct StartEffect {
    pub(crate) unit: u16,
    player: PlayerId,
    card: CardId,
    continuation: Continuation,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
enum Continuation {
    #[cfg_attr(feature = "serde", serde(rename = "MayWakeToSearch"))]
    WakeIfAsleep(crate::state::SleepId),
    MayTransform,
}

impl GameState {
    /// Still-valid wake-to-search effects awaiting capture at this player's next start.
    /// Once captured, use the turn's legal choices. No sleep IDs or pile contents
    /// are exposed, and a later sleep cannot satisfy an earlier continuation.
    pub fn scheduled_wake_searches(&self, player: PlayerId) -> usize {
        self.zone_choices.starts.iter().filter(|effect| {
            let Continuation::WakeIfAsleep(sleep) = effect.continuation else { return false };
            effect.player == player
                && effect.card.delayed_program().and_then(|p| p.search()).is_some()
                && self.unit_index(effect.unit).is_some_and(|i| self.units[i].still_asleep(sleep))
        }).count()
    }
}

impl Effects {
    #[cfg(any(test, feature = "serde"))]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none()
            && self.physical.is_none()
            && self.picks.is_empty()
            && self.links.is_empty()
            && self.bound.is_empty()
            && self.starts.is_empty()
            && !self.turn_start
    }

    pub(crate) fn expire_end(&mut self) {
        self.links.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
enum CemeteryEffect {
    Recycle,
    SearchOpponent,
}

impl CemeteryEffect {
    fn begin(self, state: &GameState, player: PlayerId, then: Option<ZoneContinuation>) -> Option<Step> {
        match state.cemetery_access(player) {
            crate::cemetery::Access::Free => self.resume(true, then),
            crate::cemetery::Access::Offer(cost) => Some(Step::Access { effect: self, cost }),
            crate::cemetery::Access::Unavailable => self.resume(false, then),
        }
    }

    fn resume(self, cemetery: bool, then: Option<ZoneContinuation>) -> Option<Step> {
        match self {
            Self::Recycle if cemetery => Some(Step::RecycleUnique),
            Self::Recycle => then.map(Step::from),
            Self::SearchOpponent => Some(Step::NameSpell { cemetery }),
        }
    }
}

/// A decision held by a resolving spell.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Prompt {
    ctx: EffectCtx,
    step: Step,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
enum Step {
    /// Browse: choose the one of the top `n` spells that goes to hand.
    BrowseTake { n: u8 },
    /// Browse and Black Mass: put the top `left` spells on the bottom, one at a time.
    /// Black Mass draws its chosen minions afterwards.
    BottomRest { left: u8, draw: bool },
    /// Black Mass: choose the next different Evil minion among the top seven, or stop.
    BlackMassPick { n:u8, up_to:u8 },
    /// Choose the next Unique card from the cemetery, or stop.
    RecycleUnique,
    /// After the first action, draw one card from either deck.
    ChooseDraw,
    /// Scorched Earth: choose the next allied site, or stop.
    ScorchedSites,
    /// Accusation: `chooser` picks the banished card from the opponent's revealed hand.
    Banish { chooser: PlayerId },
    /// Feast for Crows: name a spell.
    NameSpell { cemetery: bool },
    Access { effect: CemeteryEffect, cost: u8 },
    /// Waypoint Portal: choose the first site.
    PortalFirst,
    /// Waypoint Portal: choose a different second site.
    PortalSecond { first: u8 },
    /// Marine Voyage (`water`) or Minecart Madness: choose a site in the body or span.
    Body { water: bool },
    /// Keep the historical replay shape. The subject comes from the immutable spell plan.
    #[cfg_attr(feature = "serde", serde(rename = "PullIntoWater"))]
    PullAdjacent {
        site: u8,
        #[cfg_attr(feature = "serde", serde(skip))]
        subject: PullSubject,
    },
    /// Shapeshift: choose the allied minion that tries to transform.
    ShapeUnit,
    /// Shapeshift: look at the top `n` spells and optionally pick a minion as the new form.
    ShapeLook { n: u8 },
    /// Offer a minion, artifact or aura and remember the pending sacrifices.
    SymPick { kind: SacrificeKind, plan: Sacrifices },
    /// Choose which type of a multi-type sacrifice the opponent must match.
    SymType { slot: SacrificeKind, entity_id: u16, plan: Sacrifices },
    /// Choose a matching sacrifice when the opponent has an eligible card.
    SymMatch { slot: SacrificeKind, kind: SacrificeKind, plan: Sacrifices },
    #[cfg_attr(feature = "serde", serde(rename = "SleepAlliedSpellcaster"))]
    ChooseSleeper,
    /// Offer the caster a choice to wake a sleeping unit.
    MayWake { unit: u16, sleep: crate::state::SleepId },
    /// Search the allowed spellbook suffix after waking.
    SearchSpellbook,
    /// Monstermorphosis, at the start of the next turn: transform the disabled minion.
    Morph { unit: u16 },
}

pub(crate) fn choosing_sleeper(state: &GameState, viewer: PlayerId) -> bool {
    state.zone_choices.prompt.as_ref().is_some_and(|frame| {
        frame.player() == viewer && matches!(frame.payload().step, Step::ChooseSleeper)
    })
}

/// Only the chooser can inspect a top-relative look. Searches reveal
/// identities through their offers, never the underlying pile order.
pub(crate) fn looked_deck(state: &GameState, viewer: PlayerId) -> Option<crate::ecs::observation::LookedDeck> {
    let frame = state.zone_choices.prompt.as_ref().filter(|p| p.player() == viewer)?;
    let Prompt { ctx, step } = frame.payload();
    let count = match step {
        Step::BrowseTake { n } | Step::ShapeLook { n } | Step::BottomRest { left: n, .. } => usize::from(n),
        _ => return None,
    };
    Some(crate::ecs::observation::LookedDeck {
        source: ctx.source_card,
        deck: DeckChoice::Spellbook,
        bottom_first: false,
        cards: state.players[usize::from(viewer)].spellbook.iter().rev().take(count).copied().collect(),
    })
}

impl Prompt {
    pub(crate) fn entity_purpose(self) -> Option<ChoicePurpose> {
        match self.step {
            Step::SymPick { kind, .. } => Some(ChoicePurpose::OfferSacrifice { kind }),
            Step::SymMatch { kind, .. } => Some(ChoicePurpose::MatchSacrifice { kind }),
            _ => None,
        }
    }
}

impl AccessPayload for Prompt {
    fn source(self, _: &GameState) -> Option<CardId> {
        Some(self.ctx.source_card)
    }

    fn player(self) -> PlayerId {
        match self.step {
            Step::Banish { chooser } => chooser,
            Step::SymMatch { .. } => 1 - self.ctx.controller,
            _ => self.ctx.controller,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if player != self.player() {
            return;
        }
        let ctx = self.ctx;
        let seat = &state.players[usize::from(ctx.controller)];
        match self.step {
            Step::BrowseTake { n } => {
                for slot in distinct_top(seat.spellbook.as_slice(), usize::from(n), |_| true) {
                    offer(Action::ChooseLookedDeckCard { slot });
                }
            }
            Step::BottomRest { left, .. } => {
                let slots = distinct_top(seat.spellbook.as_slice(), usize::from(left), |_| true);
                if slots.len() > 1 {
                    for slot in slots {
                        offer(Action::ChooseLookedDeckCard { slot });
                    }
                }
            }
            Step::BlackMassPick { n,up_to } => {
                let chosen = &state.zone_choices.picks;
                let eligible = |card: CardId| {
                    card.def().cast_type() == CardType::Minion
                        && state.evil_in_hand(ctx.controller, card)
                        && !chosen.iter().any(|&(picked, _)| picked == card.0)
                };
                if chosen.len() < usize::from(up_to) {
                    for slot in distinct_top(seat.spellbook.as_slice(), usize::from(n), eligible) {
                        let card = seat.spellbook[seat.spellbook.len() - 1 - usize::from(slot)];
                        offer(Action::ChooseCard { card: Some(card) });
                    }
                }
                offer(Action::ChooseCard { card: None });
            }
            Step::RecycleUnique => {
                let owner = state.effective_cemetery_owner(ctx.controller);
                let seat = &state.players[usize::from(owner)];
                let picked = &state.zone_choices.picks;
                for (index, &card) in seat.cemetery.iter().enumerate() {
                    let taken = |i: usize| picked.iter().any(|&(p, _)| usize::from(p) == i);
                    let twin_open = seat.cemetery[..index]
                        .iter()
                        .enumerate()
                        .any(|(i, &other)| other == card && !taken(i));
                    if card.def().rarity == Rarity::Unique && !taken(index) && !twin_open {
                        offer(Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) });
                    }
                }
                offer(Action::ChooseCemeteryCard { card: None });
            }
            Step::ChooseDraw => {
                for deck in crate::resolution::draw::mandatory_decks(state, ctx.controller) {
                    offer(Action::DrawChoice { deck });
                }
            }
            Step::ScorchedSites => {
                let picked = &state.zone_choices.picks;
                for site in state.sites.iter().flatten() {
                    if site.controller == ctx.controller
                        && !site.is_rubble
                        && !picked.iter().any(|&(sq, _)| sq == u16::from(site.sq))
                    {
                        offer(Action::ChooseSquare { sq: Some(site.sq) });
                    }
                }
                offer(Action::ChooseSquare { sq: None });
            }
            Step::Banish { .. } => {
                let hand = &state.players[usize::from(1 - ctx.controller)].hand;
                for (index, card) in hand.iter().enumerate() {
                    if !hand[..index].contains(card) {
                        offer(Action::ChooseHandCard {
                            choice: HandChoice::Banish { owner: 1 - ctx.controller, hand_idx: index },
                        });
                    }
                }
            }
            Step::Access { cost, .. } => {
                if state.available_mana(player) >= u16::from(cost) {
                    offer(Action::ChoosePayment { pay: true });
                }
                offer(Action::ChoosePayment { pay: false });
            }
            Step::NameSpell { .. } => crate::search::spell_names().for_each(offer),
            Step::PortalFirst => {
                for sq in squares(site_mask(state)) {
                    offer(Action::ChooseSquare { sq: Some(sq) });
                }
            }
            Step::PortalSecond { first } => {
                for sq in squares(site_mask(state) & !bit(first)) {
                    offer(Action::ChooseSquare { sq: Some(sq) });
                }
            }
            Step::Body { water } => {
                let terrain = state.terrain_masks();
                let kind = if water { terrain.water } else { terrain.land };
                for sq in squares(kind & site_mask(state)) {
                    offer(Action::ChooseSquare { sq: Some(sq) });
                }
            }
            Step::PullAdjacent { site, subject } => {
                for id in pullable(state, ctx.controller, site, subject) {
                    offer(Action::ChooseGenesisTarget { id: Some(id), at: None });
                }
            }
            Step::ShapeUnit => {
                for unit in &state.units {
                    if !unit.is_avatar && unit.controller == ctx.controller && !unit.marked_for_death {
                        offer(Action::ChooseGenesisTarget { id: Some(unit.id), at: None });
                    }
                }
            }
            Step::ShapeLook { n } => {
                let eligible = shape_target(state).is_some();
                let minions = |card: CardId| eligible && card.def().cast_type() == CardType::Minion;
                for slot in distinct_top(seat.spellbook.as_slice(), usize::from(n), minions) {
                    let card = seat.spellbook[seat.spellbook.len() - 1 - usize::from(slot)];
                    offer(Action::ChooseCard { card: Some(card) });
                }
                offer(Action::ChooseCard { card: None });
            }
            Step::SymPick { kind, plan } | Step::SymMatch { kind, plan, .. } => {
                for id in sacrificable(state, player, kind, &plan) {
                    offer(Action::ChooseEntity { entity_id: Some(id) });
                }
                if matches!(self.step, Step::SymPick { .. }) {
                    offer(Action::ChooseEntity { entity_id: None });
                }
            }
            Step::SymType { entity_id, slot, .. } => {
                for kind in card_kinds(state, entity_id, slot) {
                    offer(Action::ChooseSacrificeType { entity_id, kind });
                }
            }
            Step::ChooseSleeper => {
                let Some(program) = ctx.source_card.delayed_program() else { return };
                for unit in &state.units {
                    if unit.controller != ctx.controller || unit.marked_for_death {
                        continue;
                    }
                    let eligible = match program.choose {
                        Sleeper::AlliedSpellcaster => is_spellcaster(state, unit),
                        Sleeper::AlliedMinion => !unit.is_avatar,
                    };
                    if eligible {
                        offer(Action::ChooseGenesisTarget { id: Some(unit.id), at: None });
                    }
                }
            }
            Step::MayWake { unit, sleep } => {
                offer(Action::ChooseWake { unit_id: unit, wake: false });
                if state.unit_index(unit).is_some_and(|i| state.units[i].still_asleep(sleep)) {
                    offer(Action::ChooseWake { unit_id: unit, wake: true });
                }
            }
            Step::SearchSpellbook => {
                let book = crate::search::searchable_of(state, ctx.controller, ctx.controller);
                let Some(search) = ctx.source_card.delayed_program().and_then(|p| p.search()) else { return };
                for (_, card) in Pool::Search(book).distinct() {
                    let eligible = match search.filter {
                        SearchFilter::AnySpell => true,
                        SearchFilter::MinionOnly => card.def().cast_type() == CardType::Minion,
                    };
                    if eligible {
                        offer(Action::ChooseCard { card: Some(card) });
                    }
                }
            }
            Step::Morph { unit } => {
                if morph_target(state, unit) {
                    let hand = seat.hand.as_slice();
                    for (index, &card) in hand.iter().enumerate() {
                        if is_monster(state, ctx.controller, card) && !hand[..index].contains(&card) {
                            offer(Action::ChooseHandCard {
                                choice: HandChoice::Transform { unit_id: unit, hand_idx: index },
                            });
                        }
                    }
                    if let Some(ZonePlan::DisableThenMayTransformAtStart { form }) = ctx.source_card.zone_plan()
                        && let Some(card) = available_form(state, ctx.controller, form)
                    {
                        offer(Action::ChooseCard { card: Some(card) });
                    }
                }
                offer(Action::ChooseCard { card: None });
            }
        }
    }
}

/// A look names a top-relative slot. A search names a card and keeps storage
/// order for replay. Both expose just the first indistinguishable copy.
#[derive(Clone, Copy)]
enum Pool<'a> {
    Look(&'a [CardId]),
    Search(&'a [CardId]),
}

impl Pool<'_> {
    fn distinct(self) -> impl Iterator<Item = (usize, CardId)> {
        let (pile, reverse) = match self {
            Self::Look(pile) => (pile, true),
            Self::Search(pile) => (pile, false),
        };
        (0..pile.len()).filter_map(move |slot| {
            let (i, earlier) = if reverse {
                let i = pile.len() - 1 - slot;
                (i, &pile[i+1..])
            } else {
                (slot, &pile[..slot])
            };
            (!earlier.contains(&pile[i])).then_some((slot, pile[i]))
        })
    }
}

fn distinct_top(pile: &[CardId], count: usize, keep: impl Fn(CardId) -> bool) -> SmallVec<[u8; 8]> {
    Pool::Look(&pile[pile.len().saturating_sub(count)..]).distinct()
        .filter_map(|(slot, card)| keep(card).then_some(slot as u8)).collect()
}

fn take_spell(state: &mut GameState, player: PlayerId, index: usize) {
    let seat = &mut state.players[usize::from(player)];
    let card = seat.spellbook.remove(index);
    seat.hand.push(card);
}

fn site_mask(state: &GameState) -> u32 {
    state.sites.iter().flatten().fold(0, |mask, site| mask | bit(site.sq))
}

/// Hold the physical spell through any interruptions and subsequent choices.
pub(super) fn begin<const TRACE: bool>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    trace: &mut Vec<TraceHit>,
) {
    ctx.begin_cast::<TRACE>(state, trace);
    state.zone_choices.physical = (!copied).then_some((ctx.source_card, owner));
    state.zone_choices.picks.clear();
    super::magic::record_magic_credit(state, &ctx);
}

/// Shared preamble and tail for the spells in this module; `start` picks the first choice.
fn cast<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
    start: impl FnOnce(&mut GameState, &mut Vec<TraceHit>) -> Option<Step>,
) -> bool {
    begin::<TRACE>(state, ctx, owner, copied, trace);
    let step = start(state, trace);
    if !step.is_some_and(|step| open(state, ctx, step)) {
        finish::<TRACE, R>(state, registry, trace);
    }
    true
}

pub(crate) fn take_then_bottom<const TRACE: bool, R: ScriptRegistry, const COUNT: u8>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    cast::<TRACE, R>(state, ctx, owner, copied, registry, trace, |state, _| {
        let looked = state.players[usize::from(ctx.controller)].spellbook.len().min(usize::from(COUNT)) as u8;
        (looked > 0).then_some(Step::BrowseTake { n: looked })
    })
}

pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(plan)=ctx.source_card.zone_plan() else {return false};
    cast::<TRACE,R>(state,ctx,owner,copied,registry,trace,|state,trace| match plan {
        ZonePlan::DrawDistinctEvilMinions {top,up_to} => {
        let looked = crate::search::searchable_top(state, ctx.controller, ctx.controller, usize::from(top)) as u8;
        let any = !distinct_top(
            state.players[usize::from(ctx.controller)].spellbook.as_slice(),
            usize::from(looked),
            |card| card.def().cast_type() == CardType::Minion && state.evil_in_hand(ctx.controller, card),
        )
        .is_empty();
        if any {
            Some(Step::BlackMassPick { n: looked,up_to })
        } else {
            bottom_rest::<TRACE>(state, ctx, looked, true, trace)
        }

        }
        ZonePlan::Sequence { first, then } => match first {
            ZoneAction::RecycleUniques => CemeteryEffect::Recycle.begin(state, ctx.controller, then),
            ZoneAction::PullAdjacent(pull) => pull.begin(state, ctx, then),
        },
        ZonePlan::DestroyChosenAlliedSitesAndContents=>Some(Step::ScorchedSites),
        ZonePlan::RevealAndBanish {caster_chooses_if_evil}=>{
            state.players[usize::from(1-ctx.controller)].reveal_whole_hand();
            accusation(state,ctx,caster_chooses_if_evil)
        }
        ZonePlan::BanishNamedSpellFromOpponentZones => CemeteryEffect::SearchOpponent.begin(state, ctx.controller, None),
        ZonePlan::LinkTwoSites=>Some(Step::PortalFirst),
        ZonePlan::LinkContiguousSites {water}=>Some(Step::Body {water}),
        ZonePlan::BindUntilSpellcaster {on_entry:false}=>{bind_evil(state,ctx);None}
        ZonePlan::DisableThenMayTransformAtStart { .. } =>{disable_until_transform(state,ctx);None}
        ZonePlan::MayTransformFromTop {..}=>shape_start(state,ctx),
        ZonePlan::MatchSacrificesByType=>sym_next(state,ctx),
        _=>unreachable!("non-spell zone plan"),
    })
}

pub(crate) fn run_delayed<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    cast::<TRACE, R>(state, ctx, owner, copied, registry, trace, |_, _| Some(Step::ChooseSleeper))
}

fn open(state: &mut GameState, ctx: EffectCtx, step: Step) -> bool {
    let prompt = Prompt { ctx, step };
    state.zone_choices.prompt = AccessPrompt::new_if(state, prompt, |choices| !choices.is_empty());
    state.zone_choices.prompt.is_some()
}

fn release_paid(state: &mut GameState) {
    if let Some((card, owner)) = state.zone_choices.physical.take() {
        state.put_resolved_card(owner, card);
    }
    state.zone_choices.picks.clear();
}

/// Move the paid card to its owner's cemetery and settle.
fn finish<const TRACE: bool, R: ScriptRegistry>(state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>) {
    release_paid(state);
    if std::mem::take(&mut state.zone_choices.turn_start) {
        return;
    }
    if state.phase != Phase::Over {
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    state.zone_choices.turn_start = false;
    state.zone_choices.starts.clear();
    state.zone_choices.pull_after_damage = None;
    state.zone_choices.draw_after_pursuit = None;
    state.zone_choices.prompt = None;
    release_paid(state);
}

/// Damage and its Deathrites precede the movement event. Redirection changes
/// the damage recipient only, and a dead original target cannot be pulled.
pub(crate) fn pull_after_damage<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    check_state_based_with::<TRACE, R>(state, registry, trace);
    if state.death_flow.is_some() {
        state.zone_choices.pull_after_damage = Some(ctx);
    } else if state.phase != Phase::Over {
        pull_to_caster::<TRACE, R>(state, ctx, registry, trace);
    }
}

fn pull_to_caster<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    use crate::ecs::relocate::{Relocation, plan_unit_relocation};
    use crate::ecs::world::Location;
    use crate::movement::{CrossingWalls, protected_from_forced_move};
    use crate::movement::spell::{AfterFire, AfterFireTail};

    // Both harpoon effects can change regions. Only the spell draws a card.
    let draw = ctx.source_card.def().cast_type() == CardType::Magic;
    let dest = Loc { sq: ctx.sq, region: ctx.region };
    let terrain = state.terrain_masks();
    let target = ctx.target_unit.and_then(|id| state.unit_index(id)).filter(|&index| {
        let unit = &state.units[index];
        (unit.sq, unit.region) != (dest.sq, dest.region)
            && !protected_from_forced_move(state, ctx.controller, unit)
            && !super::minion_flights::in_belly(state, unit)
            && geometry::may_force_to(state, unit, dest, terrain)
    });
    let walls = CrossingWalls::capture(state, terrain.wrap);
    if let Some(index) = target
        && let Ok(location) = Location::try_from(dest)
        && let Ok(plan) = plan_unit_relocation(state, index, location, Relocation::Forced)
    {
        let moves = plan.commit_with_moves();
        let crossings = walls.batch(&moves);
        let tail = if draw { AfterFireTail::DrawAfterPull(ctx) } else { AfterFireTail::Cohort };
        AfterFire::crossed::<TRACE, R>(moves, Some(tail), crossings, false, state, registry, trace);
    } else if draw {
        draw_after_pull::<TRACE, R>(state, ctx, registry, trace);
    }
}

/// Draw once the pulled unit has finished entering the site.
pub(crate) fn draw_after_pull<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        return;
    }
    if crate::movement::pursuit::waiting(state) || state.death_flow.is_some()
        || state.declared_draw.is_some() || state.vault_order.is_some()
    {
        state.zone_choices.draw_after_pursuit = Some(ctx);
    } else if let Some(super::immediate_magic::ImmediateMagicRule::DamagePullAndDraw { draw, .. })
        = ctx.source_card.immediate_magic_rule()
    {
        let physical = state.zone_choices.physical.take();
        let owner = physical.map_or(ctx.controller, |(_, owner)| owner);
        super::magic::declared_draw_or_finish::<TRACE, R>(
            state, ctx, owner, physical.is_none(), draw, registry, trace,
        );
    } else if !continuation(ctx).is_some_and(|then| open(state, ctx, then.into())) {
        finish::<TRACE, R>(state, registry, trace);
    }
}

/// Continue a pull or draw once its interruptions have ended.
pub(crate) fn resume_pull<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over || state.pursuit.is_some() || state.death_flow.is_some() || state.has_pending_response() {
        return;
    }
    if let Some(ctx) = state.zone_choices.pull_after_damage.take() {
        pull_to_caster::<TRACE, R>(state, ctx, registry, trace);
    } else if let Some(ctx) = state.zone_choices.draw_after_pursuit.take() {
        draw_after_pull::<TRACE, R>(state, ctx, registry, trace);
    }
}

/// Apply a reply to the open prompt.
pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let Prompt { ctx, step } = state.zone_choices.prompt.as_ref().ok_or("no effect choice pending")?.payload();
    // A stored offer cannot authorize a changed live domain.
    let seat = &state.players[usize::from(ctx.controller)];
    let mut offered=false;
    Prompt {ctx,step}.actions(state,player,|candidate| offered |= candidate==action);
    let valid = offered && match (step, action) {
        (Step::ShapeLook { n }, _) => seat.spellbook.len() >= usize::from(n),
        (Step::BlackMassPick { n,.. },_) => seat.spellbook.len() >= usize::from(n)
            && crate::search::searchable_top(state,ctx.controller,ctx.controller,usize::from(n))==usize::from(n),
        (Step::BrowseTake { n } | Step::BottomRest { left: n, .. }, Action::ChooseLookedDeckCard { slot }) =>
            seat.spellbook.len() >= usize::from(n)
                && distinct_top(&seat.spellbook, usize::from(n), |_| true).contains(&slot),
        _ => true,
    };
    if !valid { return Err("illegal effect choice"); }
    AccessPrompt::complete(&mut state.zone_choices.prompt, player, action, "illegal effect choice")?;
    let me = ctx.controller;
    let next = match (step, action) {
        (Step::BrowseTake { n }, Action::ChooseLookedDeckCard { slot }) => {
            let index = state.players[usize::from(me)].spellbook.len() - 1 - usize::from(slot);
            take_spell(state, me, index);
            bottom_rest::<TRACE>(state, ctx, n - 1, false, trace)
        }
        (Step::BottomRest { left, draw }, Action::ChooseLookedDeckCard { slot }) => {
            let seat = &mut state.players[usize::from(me)];
            let card = seat.spellbook.remove(seat.spellbook.len() - 1 - usize::from(slot));
            seat.spellbook.insert(0, card);
            bottom_rest::<TRACE>(state, ctx, left - 1, draw, trace)
        }
        (Step::BlackMassPick { n,up_to }, Action::ChooseCard { card: Some(card) }) => {
            state.zone_choices.picks.push((card.0, 0));
            let more = state.zone_choices.picks.len() < usize::from(up_to)
                && !distinct_top(
                    state.players[usize::from(me)].spellbook.as_slice(),
                    usize::from(n),
                    |card| {
                        card.def().cast_type() == CardType::Minion
                            && state.evil_in_hand(me, card)
                            && !state.zone_choices.picks.iter().any(|&(picked, _)| picked == card.0)
                    },
                )
                .is_empty();
            if more { Some(Step::BlackMassPick { n,up_to }) } else { take_black_mass::<TRACE>(state, ctx, n, trace) }
        }
        (Step::BlackMassPick { n,.. }, Action::ChooseCard { card: None }) => take_black_mass::<TRACE>(state, ctx, n, trace),
        (Step::RecycleUnique, Action::ChooseCemeteryCard { card: Some(CemeteryCard { index, .. }) }) => {
            state.zone_choices.picks.push((index as u16, 0));
            Some(Step::RecycleUnique)
        }
        (Step::RecycleUnique, Action::ChooseCemeteryCard { card: None }) => {
            recycle_uniques(state, ctx);
            continuation(ctx).map(Step::from)
        }
        (Step::ChooseDraw, Action::DrawChoice { deck }) => {
            crate::resolution::draw::cards::<TRACE>(state, me, deck, 1, trace);
            None
        }
        (Step::ScorchedSites, Action::ChooseSquare { sq: Some(sq) }) => {
            state.zone_choices.picks.push((u16::from(sq), 0));
            Some(Step::ScorchedSites)
        }
        (Step::ScorchedSites, Action::ChooseSquare { sq: None }) => {
            scorch::<TRACE>(state, ctx, trace);
            None
        }
        (Step::Banish { .. }, Action::ChooseHandCard { choice: HandChoice::Banish { owner, hand_idx } }) => {
            let seat = &mut state.players[usize::from(owner)];
            let card = seat.remove_hand_card(hand_idx);
            seat.banished.push(card);
            None
        }
        (Step::Access { effect, cost }, Action::ChoosePayment { pay }) => {
            if pay {
                state.record_mana_spent(me, u16::from(cost));
            }
            effect.resume(pay, continuation(ctx))
        }
        (Step::NameSpell { cemetery }, Action::ChooseCard { card: Some(card) }) => {
            crate::search::banish_named(state, me, 1 - me, card, cemetery);
            None
        }
        (Step::PortalFirst, Action::ChooseSquare { sq: Some(first) }) => Some(Step::PortalSecond { first }),
        (Step::PortalSecond { first }, Action::ChooseSquare { sq: Some(second) }) => {
            let first = Occurrence::from(state.sites[usize::from(first)].expect("chosen site"));
            let second = Occurrence::from(state.sites[usize::from(second)].expect("chosen site"));
            state.zone_choices.links.push(Link::Portal(first, second));
            None
        }
        (Step::Body { water }, Action::ChooseSquare { sq: Some(sq) }) => {
            let source = state.sites[usize::from(sq)].expect("chosen site").into();
            state.zone_choices.links.push(Link::Contiguous { source, water, controller: me });
            None
        }
        (Step::ChooseSleeper, Action::ChooseGenesisTarget { id: Some(id), .. }) => {
            put_to_sleep(state, ctx, id);
            None
        }
        (Step::MayWake { unit, .. }, Action::ChooseWake { wake, .. }) => {
            if wake {
                let index = state.unit_index(unit).expect("validated sleeper");
                state.units[index].wake();
                state.refresh_ongoing_effects();
                ctx.source_card.delayed_program().and_then(|p| p.search()).map(|_| Step::SearchSpellbook)
            } else {
                None
            }
        }
        (Step::SearchSpellbook, Action::ChooseCard { card: Some(card) }) => {
            // Search domains are suffixes. Take the topmost allowed copy.
            let index = state.players[usize::from(me)].spellbook.iter().rposition(|&held| held == card)
                .expect("validated search");
            take_spell(state, me, index);
            if ctx.source_card.delayed_program().and_then(|p| p.search()).is_some_and(|s| s.shuffle) {
                crate::search::shuffle(state, me);
            }
            None
        }
        (Step::Morph { .. }, Action::ChooseHandCard { choice: HandChoice::Transform { unit_id: unit, hand_idx } }) => {
            let card = state.players[usize::from(me)].remove_hand_card(hand_idx);
            transform_from_zone(state, me, unit, card);
            None
        }
        (Step::Morph { unit }, Action::ChooseCard { card: Some(card) }) => {
            if state.format != GameFormat::Limited {
                let collection = &mut state.players[usize::from(me)].collection;
                if let Some(slot) = collection.iter().position(|&held| held == card) {
                    collection.remove(slot);
                }
            }
            transform_from_zone(state, me, unit, card);
            None
        }
        (Step::Morph { .. }, Action::ChooseCard { card: None }) => None,
        (Step::PullAdjacent { site, .. }, Action::ChooseGenesisTarget { id: Some(id), .. }) => {
            let goal = Loc { sq: site, region: Region::Surface };
            let leg = state.live_unit(id).and_then(|unit| geometry::step_onto(state, &unit, goal))
                .and_then(|step| Leg::along(state, id, &[step]));
            ForcedMovement::new(me, leg, Tail::DrawAfterPull(ctx)).run::<TRACE, R>(state, registry, trace);
            return Ok(());
        }
        (Step::ShapeUnit, Action::ChooseGenesisTarget { id: Some(id), .. }) => {
            state.zone_choices.picks.push((id, 0));
            shape_look(state, ctx)
        }
        (Step::ShapeLook { n }, Action::ChooseCard { card }) => {
            shape_finish(state, ctx, n, card);
            None
        }
        (Step::SymPick { kind, mut plan }, Action::ChooseEntity { entity_id }) => {
            plan.caster[kind as usize] = entity_id;
            sym_stage(state, ctx, plan, kind as usize + 1)
        }
        (Step::SymType { slot, mut plan, .. }, Action::ChooseSacrificeType { kind, .. }) => {
            plan.kinds[slot as usize] = Some(kind);
            sym_types(state, ctx, plan)
        }
        (Step::SymMatch { slot, mut plan, .. }, Action::ChooseEntity { entity_id: Some(id) }) => {
            plan.opponent[slot as usize] = Some(id);
            sym_matches(state, ctx, plan, slot as usize + 1)
        }
        _ => return Err("illegal effect choice"),
    };
    if !next.is_some_and(|step| open(state, ctx, step)) {
        finish::<TRACE, R>(state, registry, trace);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Deck looks
// ---------------------------------------------------------------------------

/// Put the top `left` spells on the bottom. The player orders them unless every order is
/// the same; Black Mass then draws its chosen minions.
fn bottom_rest<const TRACE: bool>(
    state: &mut GameState,
    ctx: EffectCtx,
    left: u8,
    draw: bool,
    trace: &mut Vec<TraceHit>,
) -> Option<Step> {
    // Taking a card can suspend resolution while its controller orders the rest.
    let seat = &mut state.players[usize::from(ctx.controller)];
    if !crate::search::bottom_if_unambiguous(seat, left) {
        return Some(Step::BottomRest { left, draw });
    }
    if draw {
        draw_chosen::<TRACE>(state, ctx, trace);
    }
    None
}

/// Black Mass: set the chosen minions aside and bottom the rest of the top seven.
fn take_black_mass<const TRACE: bool>(
    state: &mut GameState,
    ctx: EffectCtx,
    n: u8,
    trace: &mut Vec<TraceHit>,
) -> Option<Step> {
    let seat = &mut state.players[usize::from(ctx.controller)];
    let chosen = state.zone_choices.picks.clone();
    // The searched spells keep their lower end as the chosen ones leave.
    let first = seat.spellbook.len().saturating_sub(n.into());
    for &(card, _) in &chosen {
        let at = (first..seat.spellbook.len()).rev().find(|&index| seat.spellbook[index].0 == card);
        if let Some(index) = at {
            seat.spellbook.remove(index);
        }
    }
    bottom_rest::<TRACE>(state, ctx, n - chosen.len() as u8, true, trace)
}

/// Black Mass: reveal the chosen minions on top of the spellbook and draw them.
fn draw_chosen<const TRACE: bool>(state: &mut GameState, ctx: EffectCtx, trace: &mut Vec<TraceHit>) {
    let chosen: SmallVec<[CardId; 3]> = state.zone_choices.picks.iter().map(|&(card, _)| CardId(card)).collect();
    if chosen.is_empty() {
        return;
    }
    let me = ctx.controller;
    let seat = &mut state.players[usize::from(me)];
    seat.spellbook.extend(chosen.iter().copied());
    seat.forget_spellbook_order();
    if !crate::catalog::site_modifiers::garden_of_eden_blocks_spell_draw(state, me) {
        // Revealed as they are drawn, even if a draw trigger delays the last of them.
        for &card in &chosen {
            state.players[usize::from(me)].reveal_hand_card(card);
        }
    }
    crate::resolution::draw::cards::<TRACE>(state, me, DeckChoice::Spellbook, chosen.len(), trace);
}

// ---------------------------------------------------------------------------
// Pendragon Legacy, Accusation, Feast for Crows
// ---------------------------------------------------------------------------

/// Shuffle the chosen Unique cards into their decks.
fn recycle_uniques(state: &mut GameState, ctx: EffectCtx) {
    let me = state.effective_cemetery_owner(ctx.controller);
    let mut indices: Vec<usize> = std::mem::take(&mut state.zone_choices.picks).into_iter().map(|(i, _)| usize::from(i)).collect();
    indices.sort_unstable_by(|a, b| b.cmp(a));
    let (mut spells, mut sites) = (false, false);
    for index in indices {
        let seat = &mut state.players[usize::from(me)];
        let card = seat.remove_cemetery_card(index);
        if card.def().card_type == CardType::Site {
            seat.atlas.push(card);
            sites = true;
        } else {
            seat.spellbook.push(card);
            spells = true;
        }
    }
    if spells {
        crate::search::shuffle(state, me);
    }
    if sites {
        let mut atlas = std::mem::take(&mut state.players[usize::from(me)].atlas);
        state.shuffle(atlas.as_mut_slice());
        let seat = &mut state.players[usize::from(me)];
        seat.atlas = atlas;
        seat.note_private_deck_order(DeckChoice::Atlas, KnownDeckEnds::default());
    }
}

/// The caster chooses the banished card when the opponent has an Evil card in hand or ally.
fn accusation(state: &GameState, ctx: EffectCtx, caster_chooses_if_evil:bool) -> Option<Step> {
    let opponent = 1 - ctx.controller;
    let seat = &state.players[usize::from(opponent)];
    if seat.hand.is_empty() {
        return None;
    }
    let evil = seat.hand.iter().any(|&card| state.evil_in_hand(opponent, card))
        || state.units.iter().any(|unit| unit.controller == opponent && state.treats_as_evil(unit, ctx.controller));
    Some(Step::Banish { chooser: if caster_chooses_if_evil && evil { ctx.controller } else { opponent } })
}

// ---------------------------------------------------------------------------
// Scorched Earth
// ---------------------------------------------------------------------------

/// Destroy each chosen site and everything there. A Gilded Aegis on a doomed minion stays
/// in play so it can try to save its bearer as both are destroyed together.
fn scorch<const TRACE: bool>(state: &mut GameState, ctx: EffectCtx, trace: &mut Vec<TraceHit>) {
    let chosen: u32 = std::mem::take(&mut state.zone_choices.picks).into_iter().fold(0, |mask, (sq, _)| mask | bit(sq as u8));
    if chosen == 0 {
        return;
    }
    state.begin_destruction();
    let doomed: Vec<u16> = state
        .units
        .iter()
        .filter(|unit| !unit.is_avatar && geometry::occupied_squares(unit) & chosen != 0)
        .map(|unit| unit.id)
        .collect();
    for &id in &doomed {
        crate::effects::kill_unit_id(state, id);
    }
    let artifacts: Vec<u16> = state
        .artifacts
        .iter()
        .filter(|artifact| {
            chosen & bit(artifact.sq) != 0
                && !(matches!(artifact.card.mortality(),Some(crate::generated_rule_permissions::Mortality::HealBearerAndBanishSelf{..})) && artifact.carried_by.is_some_and(|id| doomed.contains(&id)))
        })
        .map(|artifact| artifact.id)
        .collect();
    for id in artifacts {
        if let Some(slot) = state.artifacts.iter().position(|artifact| artifact.id == id) {
            let _ = remove_artifact_at(state, slot, ArtifactDestination::Cemetery, ArtifactOrder::KeepOrder);
        }
    }
    let auras: Vec<u16> = state.auras.iter().filter(|aura| aura.sq_mask & chosen != 0).map(|aura| aura.id).collect();
    for id in auras {
        if let Some(slot) = state.auras.iter().position(|aura| aura.id == id) {
            let _ = dispel_aura(state, slot);
        }
    }
    for sq in squares(chosen) {
        crate::effects::destroy_site::<TRACE>(state, sq, ctx.controller, trace);
    }
    state.refresh_ongoing_effects();
}

// ---------------------------------------------------------------------------
// Adjacent pulls and zone action continuations
// ---------------------------------------------------------------------------

impl From<ZoneContinuation> for Step {
    fn from(then: ZoneContinuation) -> Self {
        match then {
            ZoneContinuation::Draw => Self::ChooseDraw,
        }
    }
}

// Resuming a choice uses the same sequence as the cast, including for copied spells.
fn continuation(ctx: EffectCtx) -> Option<ZoneContinuation> {
    match ctx.source_card.zone_plan()? {
        ZonePlan::Sequence { then, .. } => then,
        _ => None,
    }
}

fn pullable(state: &GameState, caster: PlayerId, site: u8, subject: PullSubject) -> impl Iterator<Item = u16> + '_ {
    let near = adjacent_mask(site, state.edges_connected());
    let goal = Loc { sq: site, region: Region::Surface };
    state.units.iter().filter(move |unit| {
        let occupied = geometry::occupied_squares(unit);
        unit.region == Region::Surface
            && !unit.marked_for_death
            && near & occupied != 0
            && occupied & bit(site) == 0
            && !geometry::expands(unit)
            && geometry::step_onto(state, unit, goal).is_some()
            && (subject != PullSubject::SurfaceMinion || !unit.is_avatar)
            && !crate::movement::protected_from_forced_move(state, caster, unit)
    }).map(|unit| unit.id)
}

impl AdjacentPull {
    fn begin(self, state: &GameState, ctx: EffectCtx, then: Option<ZoneContinuation>) -> Option<Step> {
        // A Ward removes the target but leaves the independent draw.
        let Some(site) = ctx.target_sq else { return then.map(Step::from) };
        if usize::from(site) >= state.sites.len() { return None; }
        let terrain = state.terrain_masks();
        let sites = if self.destination == PullSite::Land { terrain.land } else { terrain.water };
        let valid_site = sites & bit(site) != 0
            && state.sites[usize::from(site)].is_some_and(|s| !s.is_rubble);
        let eligible = valid_site && pullable(state, ctx.controller, site, self.subject).next().is_some();
        match SelectionDecision::classify(valid_site, eligible) {
            SelectionDecision::Cancel => None,
            SelectionDecision::Skip => then.map(Step::from),
            SelectionDecision::Choose => Some(Step::PullAdjacent { site, subject: self.subject }),
        }
    }
}

fn shape_start(state: &GameState, ctx: EffectCtx) -> Option<Step> {
    let allied = state.units.iter().any(|unit| !unit.is_avatar && unit.controller == ctx.controller && !unit.marked_for_death);
    if allied { Some(Step::ShapeUnit) } else { shape_look(state, ctx) }
}

fn shape_look(state: &GameState, ctx: EffectCtx) -> Option<Step> {
    let ZonePlan::MayTransformFromTop {look}=ctx.source_card.zone_plan()? else {return None};
    let n=state.players[usize::from(ctx.controller)].spellbook.len().min(usize::from(look)) as u8;
    (n > 0).then_some(Step::ShapeLook { n })
}

/// The allied minion that is still able to transform.
fn shape_target(state: &GameState) -> Option<u16> {
    let &(id, _) = state.zone_choices.picks.first()?;
    let unit = &state.units[state.unit_index(id)?];
    (!unit.marked_for_death && !state.unit_cannot_be_modified(unit)).then_some(id)
}

/// Transform into the chosen minion and bottom the rest of the top five in random order.
fn shape_finish(state: &mut GameState, ctx: EffectCtx, n: u8, chosen: Option<CardId>) {
    let me = ctx.controller;
    let target = shape_target(state);
    let seat = &mut state.players[usize::from(me)];
    let top = seat.spellbook.len();
    let mut taken = None;
    if let Some(card) = chosen {
        let at = (top - usize::from(n)..top).rev().find(|&index| seat.spellbook[index] == card);
        taken = at.map(|index| seat.spellbook.remove(index));
    }
    let left = usize::from(n) - usize::from(taken.is_some());
    let len = seat.spellbook.len();
    let mut rest: Vec<CardId> = seat.spellbook.drain(len - left..).collect();
    state.shuffle(rest.as_mut_slice());
    let seat = &mut state.players[usize::from(me)];
    for card in rest {
        seat.spellbook.insert(0, card);
    }
    seat.forget_spellbook_order();
    if let (Some(card), Some(id)) = (taken, target) {
        transform_from_zone(state, me, id, card);
    }
}

// ---------------------------------------------------------------------------
// Symmetric Suffering
// ---------------------------------------------------------------------------

/// The three columns are indexed by the caster's original sacrifice slots.
/// The matched type can differ from that slot for a multi-type card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct Sacrifices {
    caster: [Option<u16>; 3],
    kinds: [Option<SacrificeKind>; 3],
    opponent: [Option<u16>; 3],
}

impl Sacrifices {
    fn selected(&self) -> impl Iterator<Item = u16> {
        self.caster.iter().chain(self.opponent.iter()).flatten().copied()
    }
}

const SACRIFICE_KINDS: [SacrificeKind; 3] = [
    SacrificeKind::Minion, SacrificeKind::Artifact, SacrificeKind::Aura,
];

/// "Automatons are artifacts that are minions" (Codex, Automaton). Silence
/// leaves a printed type.
pub(crate) fn is_automaton(state: &GameState, unit: &Unit) -> bool {
    !unit.is_avatar && (unit.card.def().keywords.has(Keywords::AUTOMATON)
        || state.unit_keywords(unit).has(Keywords::AUTOMATON))
}

/// Every Automaton with a location that `at` accepts.
pub(crate) fn automatons_where(state: &GameState, at: impl Fn(crate::grid::Loc) -> bool) -> SmallVec<[u16; 4]> {
    state.units.iter()
        .filter(|unit| is_automaton(state, unit) && geometry::locations(state, unit).any(&at))
        .map(|unit| unit.id)
        .collect()
}

fn is_animated_aura(state: &GameState, id: u16) -> bool {
    state.auras.iter().any(|aura| aura.id == id && aura.animation.is_some())
}

fn sacrificable(
    state: &GameState,
    player: PlayerId,
    kind: SacrificeKind,
    plan: &Sacrifices,
) -> SmallVec<[u16; 8]> {
    let mut out: SmallVec<[u16; 8]> = SmallVec::new();
    match kind {
        SacrificeKind::Minion => out.extend(
            state
                .units
                .iter()
                .filter(|unit| !unit.is_avatar && unit.controller == player && unit.is_alive())
                .map(|unit| unit.id),
        ),
        SacrificeKind::Artifact => {
            out.extend(
                state
                    .artifacts
                    .iter()
                    .filter(|artifact| state.artifact_controller(artifact) == Some(player))
                    .map(|artifact| artifact.id),
            );
            out.extend(
                state
                    .units
                    .iter()
                    .filter(|unit| {
                        !unit.is_avatar && unit.controller == player && !unit.marked_for_death
                            && unit.death_request.is_none() && is_automaton(state, unit)
                    })
                    .map(|unit| unit.id),
            );
        }
        SacrificeKind::Aura => out.extend(
            state
                .auras
                .iter()
                .filter(|aura| crate::ecs::forms::aura_controller(state, aura) == player)
                .map(|aura| aura.id),
        ),
    }
    out.retain(|id| !plan.selected().any(|picked| picked == *id));
    out
}

/// The types a sacrificed card has: Automatons are minions and artifacts, animated auras are
/// minions and auras.
fn card_kinds(state: &GameState, id: u16, slot: SacrificeKind) -> SmallVec<[SacrificeKind; 2]> {
    use SacrificeKind::*;
    if state.unit_index(id).is_some_and(|index| is_automaton(state, &state.units[index])) {
        SmallVec::from_slice(&[Minion, Artifact])
    } else if is_animated_aura(state, id) && state.unit_index(id).is_some() {
        SmallVec::from_slice(&[Minion, Aura])
    } else {
        SmallVec::from_slice(&[slot])
    }
}

fn sym_next(state: &mut GameState, ctx: EffectCtx) -> Option<Step> {
    sym_stage(state, ctx, Sacrifices::default(), 0)
}

fn sym_stage(state: &mut GameState, ctx: EffectCtx, plan: Sacrifices, start: usize) -> Option<Step> {
    for kind in SACRIFICE_KINDS.into_iter().skip(start) {
        if !sacrificable(state, ctx.controller, kind, &plan).is_empty() {
            return Some(Step::SymPick { kind, plan });
        }
    }
    sym_types(state, ctx, plan)
}

fn sym_types(state: &mut GameState, ctx: EffectCtx, mut plan: Sacrifices) -> Option<Step> {
    for slot in SACRIFICE_KINDS {
        let index = slot as usize;
        let Some(entity_id) = plan.caster[index] else { continue };
        if plan.kinds[index].is_some() { continue; }
        let kinds = card_kinds(state, entity_id, slot);
        if kinds.len() > 1 {
            return Some(Step::SymType { slot, entity_id, plan });
        }
        plan.kinds[index] = Some(kinds[0]);
    }
    sym_matches(state, ctx, plan, 0)
}

fn sym_matches(state: &mut GameState, ctx: EffectCtx, plan: Sacrifices, start: usize) -> Option<Step> {
    for slot in SACRIFICE_KINDS.into_iter().skip(start) {
        let Some(kind) = plan.kinds[slot as usize] else { continue };
        if !sacrificable(state, 1 - ctx.controller, kind, &plan).is_empty() {
            return Some(Step::SymMatch { slot, kind, plan });
        }
    }
    // Resolve only after both players have committed their complete selections.
    for id in plan.selected() {
        if let Some(index) = state.unit_index(id) {
            state.units[index].request_sacrifice();
        } else if let Some(slot) = state.artifacts.iter().position(|artifact| artifact.id == id) {
            let _ = remove_artifact_at(state, slot, ArtifactDestination::Cemetery, ArtifactOrder::KeepOrder);
        } else if let Some(slot) = state.auras.iter().position(|aura| aura.id == id) {
            let _ = dispel_aura(state, slot);
        }
    }
    state.refresh_ongoing_effects();
    None
}

/// Nearby Evil minions: Bind Evil's targets.
pub(crate) fn magic_choices(state: &GameState, caster: &Unit, spell: CardId, mut add: impl FnMut(Option<u8>, Option<u16>)) {
    for unit in &state.units {
        if !unit.is_avatar
            && state.treats_as_evil(unit, caster.controller)
            && geometry::in_proximity(state, caster, unit, true)
            && super::magic::can_target_unit(state, caster, spell, unit)
        {
            add(None, Some(unit.id));
        }
    }
}

// ---------------------------------------------------------------------------
// Bind Evil, Dream-Quest, Monstermorphosis
// ---------------------------------------------------------------------------

fn is_spellcaster(state: &GameState, unit: &Unit) -> bool {
    unit.is_avatar || state.unit_keywords(unit).has(Keywords::SPELLCASTER)
}

fn is_monster(state: &GameState, owner: PlayerId, card: CardId) -> bool {
    card.def().cast_type() == CardType::Minion
        && state.types_off_realm(owner, card) & crate::generated_cards::MONSTER_MINION_TYPE != 0
}

/// A ward absorbs the first spell aimed at an enemy minion; `true` when it did.
fn warded(state: &mut GameState, ctx: EffectCtx, index: usize) -> bool {
    state.units[index].controller != ctx.controller && crate::effects::consume_ward(&mut state.units[index])
}

/// Disable the target Evil minion until an adjacent Spellcaster releases it. The target only
/// has to be Evil as the spell is cast and resolves.
fn bind_evil(state: &mut GameState, ctx: EffectCtx) {
    let Some(index) = ctx.target_unit.and_then(|id| state.unit_index(id)) else {
        return;
    };
    let unit = state.units[index];
    if !state.treats_as_evil(&unit, ctx.controller) || warded(state, ctx, index) {
        return;
    }
    if !state.unit_cannot_be_modified(&unit) {
        bind_until_released(state,unit.id);
    }
}

/// Disable `id` until an adjacent Spellcaster taps to release it (Shackled Demon).
pub(crate) fn bind_until_released(state: &mut GameState, id: u16) {
    if let Some(index) = state.unit_index(id) {
        state.units[index].disabled = true;
        if !state.zone_choices.bound.contains(&id) {
            state.zone_choices.bound.push(id);
        }
        state.refresh_ongoing_effects();
    }
}

/// Monstermorphosis: disable the target until the caster's next turn, when it may transform.
fn disable_until_transform(state: &mut GameState, ctx: EffectCtx) {
    let Some(index) = ctx.target_unit.and_then(|id| state.unit_index(id)) else {
        return;
    };
    if state.units[index].is_avatar || warded(state, ctx, index) || state.unit_cannot_be_modified(&state.units[index]) {
        return;
    }
    let unit = &mut state.units[index];
    unit.add_disable_until_start(1 << ctx.controller);
    let id = unit.id;
    schedule_start(state, ctx, id, Continuation::MayTransform);
    state.refresh_ongoing_effects();
}

/// Only schedule the continuation when the chosen unit can actually fall asleep.
fn put_to_sleep(state: &mut GameState, ctx: EffectCtx, id: u16) {
    let Some(index) = state.unit_index(id) else {
        return;
    };
    if state.units[index].is_avatar || state.unit_cannot_be_modified(&state.units[index]) {
        return;
    }
    let sleep = state.units[index].fall_asleep();
    if ctx.source_card.delayed_program().is_some_and(|p| p.next_start.is_some()) {
        schedule_start(state, ctx, id, Continuation::WakeIfAsleep(sleep));
    }
    state.refresh_ongoing_effects();
}

fn morph_target(state: &GameState, unit: u16) -> bool {
    state.unit_index(unit).is_some_and(|index| {
        let unit = &state.units[index];
        !unit.marked_for_death && !unit.is_avatar && !state.unit_cannot_be_modified(unit)
    })
}

fn schedule_start(state: &mut GameState, ctx: EffectCtx, unit: u16, continuation: Continuation) {
    state.zone_choices.starts.push(StartEffect {
        unit, player: ctx.controller, card: ctx.source_card, continuation,
    });
}

/// Transfer each due occurrence exactly once. A departed target expires here.
/// Effects registered during resolution belong to the following turn.
pub(crate) fn capture_start(state: &mut GameState, mut enqueue: impl FnMut(StartEffect)) {
    let player = state.active_player;
    for effect in state.zone_choices.starts.extract_if(.., |e| e.player == player) {
        if state.realm.unit_index(effect.unit).is_some() {
            enqueue(effect);
        }
    }
}

pub(crate) fn start_trigger<const TRACE: bool>(state: &mut GameState, effect: StartEffect, trace: &mut Vec<TraceHit>) {
    let StartEffect { unit, player, continuation, .. } = effect;
    let Some(index) = state.unit_index(unit) else {
        return;
    };
    let target = &state.units[index];
    let step = match continuation {
        Continuation::WakeIfAsleep(sleep) if target.still_asleep(sleep) => Step::MayWake { unit, sleep },
        Continuation::WakeIfAsleep(_) => return,
        Continuation::MayTransform => Step::Morph { unit },
    };
    if TRACE {
        trace.push(TraceHit { card: effect.card, controller: player, hook_kind: HookKind::StartOfTurn });
    }
    let ctx = EffectCtx {
        source_card: effect.card,
        source_unit: Some(unit),
        controller: player,
        sq: target.sq,
        region: target.region,
        target_unit: None,
        target_sq: None,
    };
    state.zone_choices.turn_start = open(state, ctx, step);
}

// ---------------------------------------------------------------------------
// Site abilities: Gilman House, Sinister Pond
// ---------------------------------------------------------------------------


/// Minions at the site that may be transformed.
fn transformable_at(state: &GameState, sq: u8) -> impl Iterator<Item = &Unit> {
    state.units.iter().filter(move |unit| {
        !unit.is_avatar
            && !unit.marked_for_death
            && unit.death_request.is_none()
            && unit.region != Region::Void
            && !state.unit_ignores_site_abilities(unit)
            && geometry::occupied_squares(unit) & bit(sq) != 0
            && !state.unit_cannot_be_modified(unit)
    })
}

fn available_form(state: &GameState, player: PlayerId, card: CardId) -> Option<CardId> {
    (state.format == GameFormat::Limited || state.players[usize::from(player)].collection.contains(&card)).then_some(card)
}

/// Mana to pay for turning `mortal` into the Evil minion `evil`: the difference in cost.
fn pond_cost(evil: CardId, mortal: CardId) -> u8 {
    evil.def().cost.unwrap_or(0).saturating_sub(mortal.def().cost.unwrap_or(0))
}

pub(crate) fn visit_site_targets(
    state: &GameState, player: PlayerId, site: &crate::state::Site, mut emit: impl FnMut(SiteTarget),
) {
    if let Some(ZonePlan::CollectionForm { water, form })=site.card.zone_plan() {
        if site.controller == player
            && state.thresholds_of(player).water >= water
            && available_form(state, player, form).is_some()
        {
            for unit in transformable_at(state, site.sq) {
                emit(SiteTarget::Unit(unit.id));
            }
        }
    } else if site.card.zone_plan()==Some(ZonePlan::MortalToEvilFromHand) {
        let hand = &state.players[usize::from(player)].hand;
        let mana = state.available_mana(player);
        for unit in transformable_at(state, site.sq) {
            if state.effective_minion_types(unit) & MORTAL_MINION_TYPE == 0 {
                continue;
            }
            for (index, &card) in hand.iter().enumerate() {
                if card.def().cast_type() == CardType::Minion
                    && !hand[..index].contains(&card)
                    && state.evil_in_hand(player, card)
                    && u16::from(pond_cost(card, unit.card)) <= mana
                {
                    emit(SiteTarget::Transform { unit_id: unit.id, hand_idx: index });
                }
            }
        }
    }
}

pub(crate) fn activate_site<const TRACE: bool>(
    state: &mut GameState, player: PlayerId, site: crate::state::Site,
    target: SiteTarget, trace: &mut Vec<TraceHit>,
) -> Result<bool, ActionError> {
    let mut legal = false;
    visit_site_targets(state, player, &site, |choice| legal |= target == choice);
    if !legal { return Ok(false); }
    let id = match target {
        SiteTarget::Unit(id) | SiteTarget::Transform { unit_id: id, .. } => id,
        _ => unreachable!("validated transformation"),
    };
    let form = if let Some(ZonePlan::CollectionForm { form, .. }) = site.card.zone_plan() {
        let card = available_form(state, player, form).ok_or("no Horrible Hybrids")?;
        if state.format != GameFormat::Limited {
            let collection = &mut state.players[usize::from(player)].collection;
            let slot = collection.iter().position(|&held| held == card).ok_or("no Horrible Hybrids")?;
            collection.remove(slot);
        }
        card
    } else {
        let SiteTarget::Transform { hand_idx: index, .. } = target else { unreachable!("validated hand card") };
        let mortal = state.units[state.unit_index(id).ok_or("no minion")?].card;
        let cost = pond_cost(state.players[usize::from(player)].hand[index], mortal);
        if !state.pay_mana(player, cost) {
            return Err(ActionError::InsufficientResources("not enough mana"));
        }
        state.players[usize::from(player)].remove_hand_card(index)
    };
    if TRACE {
        trace.push(TraceHit { card: site.card, controller: player, hook_kind: HookKind::Activate });
    }
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, None, None);
    transform_from_zone(state, player, id, form);
    Ok(true)
}

// ---------------------------------------------------------------------------
// As-if-adjacent movement
// ---------------------------------------------------------------------------

// One query for a single unit. Hops can change location and carrier, and
// entry restrictions can narrow the traversable terrain along the path.
pub(crate) type LinkReach = std::collections::HashMap<
    (u8, u8, u8, Option<u16>, u32, u32, u32, bool), [u32; 4],
>;

/// Site abilities and spells grant adjacency to specific units. They
/// leave the region, terrain and entry checks of a normal step intact.
fn linked_squares(state: &GameState, unit: &Unit, from: Loc, terrain: TerrainMasks) -> u32 {
    let mut choices = super::site_triggers::linked_squares(state, unit, from, terrain.void);
    let here = bit(from.sq);
    if from.region != Region::Void {
        for link in &state.zone_choices.links {
            let sites = link.squares(state, unit.controller, terrain);
            if sites & here != 0 {
                choices |= sites & !here;
            }
        }
    }
    choices
}

/// An as-if-adjacent step may use any cardinal direction, even between
/// two physically neighboring sites.
pub(crate) fn linked_step(state: &GameState, unit: &Unit, from: Loc, to: Loc) -> bool {
    if from.sq == to.sq { return false; }
    let terrain = state.terrain_masks();
    geometry::translated_parts(unit, to, terrain).all(|(part, dest)| {
        linked_squares(state, unit, part, terrain) & bit(dest.sq) != 0
    })
}

/// A Giant can take a link only when each part has a link in the same
/// direction. A growing pseudopod moves just its chosen part.
fn linked_destinations(
    state: &GameState, unit: &Unit, terrain: TerrainMasks, keywords: Keywords,
) -> [u32; 4] {
    use crate::grid::{StepRules, reachable_masks_with_rules};
    let from = Loc { sq: unit.sq, region: unit.region };
    let reach = |at: Loc| {
        let linked = linked_squares(state, unit, at, terrain);
        if linked == 0 { return [0; 4]; }
        let rules = StepRules { linked: Some(linked), ..Default::default() };
        reachable_masks_with_rules(terrain, at, keywords, unit.is_avatar, 1, rules)
    };
    let mut targets = reach(from);
    if targets == [0; 4] { return targets; }
    let permits = geometry::entry_check(state, unit, keywords, geometry::Entry::Linked);
    for (region, mask) in crate::casting::minion::REGIONS.into_iter().zip(&mut targets) {
        for sq in squares(*mask) {
            let to = Loc { sq, region };
            let allowed = if unit.footprint.is_none() || geometry::expands(unit) {
                permits(from, to)
            } else {
                geometry::legal_placement(state, unit, to, terrain)
                    && geometry::translated_parts(unit, to, terrain).all(|(part, dest)| {
                        permits(part, dest)
                            && (part == from || reach(part)[dest.region as usize] & bit(dest.sq) != 0)
                    })
            };
            if !allowed { *mask &= !bit(sq); }
        }
    }
    targets
}

/// Include linked steps before, after or between ordinary steps.
pub(crate) fn apply_movement_rules(
    state: &GameState,
    unit: &Unit,
    terrain: TerrainMasks,
    keywords: Keywords,
    masks: &mut [u32; 4],
    steps: u8,
    links: &mut LinkReach,
) {
    if steps == 0 || unit.is_disabled() || keywords.has(Keywords::IMMOBILE) {
        return;
    }
    if state.zone_choices.links.is_empty() {
        use crate::sites::rules::SiteTrigger::{ConnectBurrowedAlliedSites, ConnectVoidAdjacency};
        if !keywords.has(Keywords::VOIDWALK | Keywords::BURROWING)
            || (steps > 1 && !state.sites.iter().flatten().any(|site| {
                matches!(site.card.site_trigger(), Some(ConnectBurrowedAlliedSites | ConnectVoidAdjacency))
            }))
        {
            return;
        }
    }
    let first = linked_destinations(state, unit, terrain, keywords);
    if steps == 1 {
        for (mask, more) in masks.iter_mut().zip(first) { *mask |= more; }
        return;
    }
    let mut reachable = |u: &Unit, remaining: u8| {
        let key = (remaining, u.sq, u.region as u8, u.carried_by,
                   terrain.land, terrain.water, terrain.void_overlap, terrain.wrap);
        if let Some(&cached) = links.get(&key) {
            return cached;
        }
        // Keep linked subpaths in the raw distance calculation. A follower's
        // restriction needs that distance and is applied once by reachable_by.
        let masks = state.movement_with_links(u, terrain, remaining, links);
        links.insert(key, masks);
        masks
    };
    // A route can't leave a Sphere of Animosity and come back.
    let inside = crate::catalog::sites_auras::sphere_of_animosity_mask(state, unit).unwrap_or(u32::MAX);
    let mut extra = [0u32; 4];
    for taken in 0..steps {
        let mut hops = first;
        if taken != 0 {
            hops = [0; 4];
            for (region, mask) in crate::casting::minion::REGIONS.into_iter().zip(reachable(unit, taken)) {
                for sq in squares(mask) {
                    let mut placed = geometry::at_anchor(unit, Loc { sq, region });
                    placed.carried_by = None;
                    let choices = linked_destinations(state, &placed, terrain, state.unit_keywords(&placed));
                    for (dest, more) in hops.iter_mut().zip(choices) { *dest |= more; }
                }
            }
        }
        let remaining = steps - taken - 1;
        for (region, mask) in crate::casting::minion::REGIONS.into_iter().zip(hops) {
            let dests = mask & inside;
            extra[region as usize] |= dests;
            if remaining == 0 { continue; }
            for sq in squares(dests) {
                let mut moved = geometry::at_anchor(unit, Loc { sq, region });
                moved.carried_by = None;
                let onward = reachable(&moved, remaining);
                for (mask, more) in extra.iter_mut().zip(onward) { *mask |= more; }
            }
        }
    }
    extra[unit.region as usize] &= !bit(unit.sq);
    for (mask, more) in masks.iter_mut().zip(extra) {
        *mask |= more;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::card_by_name;
    use crate::engine::{DeckSpec, create_game};
    use crate::effects::NoopRegistry;

    #[test]
    fn adjacent_pull_uses_the_supplied_site_subject_and_continuation() {
        let card = |name| card_by_name(name).unwrap();
        let deck = || DeckSpec {
            avatar: card("Sorcerer"), atlas: vec![], spellbook: vec![], collection: vec![],
        };
        let mut state = create_game([deck(), deck()], 1);
        state.phase = Phase::Main;
        for (sq, site) in state.sites.iter_mut().enumerate().take(3) {
            *site = Some(crate::state::Site::played(card("Valley"), 0, sq as u8));
        }
        let avatar = state.players[0].avatar_unit_id;
        let index = state.unit_index(avatar).unwrap();
        state.units[index].sq = 0;
        let ctx = EffectCtx {
            source_card: card("Zap!"), source_unit: Some(avatar), controller: 0, sq: 0,
            region: Region::Surface, target_unit: None, target_sq: Some(1),
        };
        let draw = Some(ZoneContinuation::Draw);
        let land = AdjacentPull { destination: PullSite::Land, subject: PullSubject::SurfaceMinion };
        let water = AdjacentPull { destination: PullSite::Water, ..land };
        // Codex, Ward. After declaration, a removed target cancels only the pull.
        let protected = EffectCtx { target_sq: None, ..ctx };
        assert_eq!(land.begin(&state, protected, draw), Some(Step::ChooseDraw));
        assert_eq!(land.begin(&state, protected, None), None);
        let outside = EffectCtx { target_sq: Some(u8::MAX), ..ctx };
        assert_eq!(land.begin(&state, outside, draw), None);
        assert_eq!(water.begin(&state, ctx, draw), None);
        assert_eq!(land.begin(&state, ctx, draw), Some(Step::ChooseDraw));
        assert_eq!(land.begin(&state, ctx, None), None);
        let id = crate::effects::summon_token_at(&mut state, "Foot Soldier", 1, 2, Region::Surface).unwrap();
        let step = land.begin(&state, ctx, None).unwrap();
        let mut offers = vec![];
        Prompt { ctx, step }.actions(&state, 0, |a| offers.push(a));
        let action = Action::ChooseGenesisTarget { id: Some(id), at: None };
        assert_eq!(offers, [action]);
        assert!(open(&mut state, ctx, step));
        respond::<false, _>(&mut state, PromptReply {
            player: 0, action, registry: &NoopRegistry, trace: &mut vec![],
        }).unwrap();
        assert_eq!(state.units[state.unit_index(id).unwrap()].sq, 1);
        assert!(state.zone_choices.prompt.is_none());
    }

    #[test]
    fn wake_belongs_to_one_sleep_even_after_start_capture() {
        let card = card_by_name("Dream-Quest").unwrap();
        let deck = || DeckSpec { avatar: card_by_name("Sorcerer").unwrap(), atlas: vec![], spellbook: vec![], collection: vec![] };
        let mut s = create_game([deck(), deck()], 1);
        s.active_player = 0;
        let unit = s.players[0].avatar_unit_id;
        // Isolate the continuation guard from the cast eligibility check.
        let i = s.unit_index(unit).unwrap();
        let sleep = s.units[i].fall_asleep();
        s.zone_choices.starts.push(StartEffect { unit, player: 0, card, continuation: Continuation::WakeIfAsleep(sleep) });
        let mut due = vec![];
        capture_start(&mut s, |effect| due.push(effect));
        s.units[i].wake();
        let replacement = s.units[i].fall_asleep();
        assert_ne!(sleep, replacement);
        start_trigger::<false>(&mut s, due.pop().unwrap(), &mut vec![]);
        assert!(s.zone_choices.prompt.is_none());
        assert!(s.units[i].still_asleep(replacement));
    }

    #[test]
    fn delayed_effects_transfer_once_in_order_and_expire_with_missing_targets() {
        let card = card_by_name("Avatar of Earth").unwrap();
        let deck = || DeckSpec { avatar: card, atlas: vec![], spellbook: vec![], collection: vec![] };
        let mut state = create_game([deck(), deck()], 1);
        let unit = state.players[0].avatar_unit_id;
        let first = StartEffect { unit, player: 0, card, continuation: Continuation::MayTransform };
        state.zone_choices.starts.extend([
            first,
            StartEffect { player: 1, ..first },
            StartEffect { unit: u16::MAX, ..first },
            StartEffect { continuation: Continuation::WakeIfAsleep(Default::default()), ..first },
        ]);
        state.active_player = 0;
        let mut due = Vec::new();
        capture_start(&mut state, |effect| due.push(effect.continuation));
        assert!(matches!(due.as_slice(), [Continuation::MayTransform, Continuation::WakeIfAsleep(_)]));
        capture_start(&mut state, |_| panic!("duplicate occurrence"));
        assert_eq!(state.zone_choices.starts.len(), 1);
        state.active_player = 1;
        capture_start(&mut state, |effect| assert_eq!(effect.player, 1));
        assert!(state.zone_choices.starts.is_empty());
    }

    #[test]
    fn terminal_zone_prompt_returns_only_paid_cards_once() {
        let spell = card_by_name("Browse").unwrap();
        let deck = || DeckSpec {
            avatar: card_by_name("Avatar of Earth").unwrap(),
            atlas: vec![], spellbook: vec![], collection: vec![],
        };
        for copied in [false, true] {
            let mut s = create_game([deck(), deck()], 1);
            s.phase = Phase::Main;
            s.players[0].spellbook.push(spell);
            let ctx = EffectCtx {
                source_card: spell, source_unit: None, controller: 0, sq: 0,
                region: Region::Surface, target_unit: None, target_sq: None,
            };
            take_then_bottom::<false, _, 3>(&mut s, ctx, 1, copied, &NoopRegistry, &mut vec![]);
            assert!(s.zone_choices.prompt.is_some());
            schedule_start(&mut s, ctx, 1, Continuation::WakeIfAsleep(Default::default()));
            s.phase = Phase::Over;
            cancel(&mut s);
            cancel(&mut s);
            assert!(s.zone_choices.is_empty());
            assert_eq!(s.players[1].cemetery.len(), usize::from(!copied));
            assert!(s.players[0].cemetery.is_empty());
        }
    }
}
