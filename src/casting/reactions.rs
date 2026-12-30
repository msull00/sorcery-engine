//! Declarations and resolution of reactions to paid spells.
use crate::engine::CastDeclaration;
use crate::cards::CardId;
use crate::combat::Battle;
use crate::ecs::forms;
use crate::ecs::geometry::{at_anchor, in_proximity, locations, regions_at};
use crate::ecs::interrupt::Window;
use crate::ecs::turn::{Choice, TurnProgress};
use crate::effects::{ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply};
use crate::generated_rule_permissions::CastReaction::*;
use crate::grid::{Loc, Region, TerrainMasks, bit, nearby_mask};
use crate::movement::{MovePath, steps_from, walk};
use crate::state::{GameState, Phase, PlayerId, Unit};
use crate::turn::order::TriggerOrder;
use crate::unit_magic::PreparedMagic;
use smallvec::SmallVec;
use std::collections::VecDeque;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct CastReactions {
    progress: TurnProgress<Cast>,
    waiting: bool,
    #[cfg_attr(feature = "ecs-replay", serde(skip))]
    advancing: bool,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Cast {
    payment: Option<Payment>,
    player: PlayerId,
    sources: Sources,
    enchantress: Option<(u16, CardId)>,
    own_order: TriggerOrder<Reaction, 2>,
    own_declared: VecDeque<(Reaction, Option<u16>)>,
    animation_first: bool,
    stage: Stage,
    #[cfg_attr(feature = "ecs-replay", serde(rename = "copy_sites", skip_serializing_if = "SmallVec::is_empty"))]
    copy_targets: SmallVec<[u16; 3]>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum Payment {
    Magic(PreparedMagic, PlayerId),
    DodgeRoll(Box<Battle>),
    Valor(Box<Battle>),
    Permanent(crate::casting::permanent::Paid, PlayerId),
    Collection(forms::Spell, PlayerId),
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Sources {
    caster: u16,
    caster_card: CardId,
    reactor: PlayerId,
    rings: SmallVec<[(u16,CardId); 1]>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "SmallVec::is_empty"))]
    thumb_screws: SmallVec<[(u16, PlayerId); 1]>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "SmallVec::is_empty"))]
    sylvan: SmallVec<[u16; 1]>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "SmallVec::is_empty"))]
    blessings: SmallVec<[crate::catalog::book_of_blessings::Blessing; 1]>,
    fenvale: bool,
    order: TriggerOrder<OpposingReaction, 4>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "SmallVec::is_empty"))]
    own_courts: SmallVec<[MobbedCourt; 1]>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "SmallVec::is_empty"))]
    orbs: SmallVec<[(u16, PlayerId); 1]>,
    #[cfg_attr(feature = "ecs-replay", serde(rename = "combat_artifact", skip_serializing_if = "Option::is_none"))]
    artifact_caster: Option<u16>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum Stage {
    Order,
    OwnOrder,
    Bind(Reaction),
    Fenvale,
    Orb(u16),
    ReturnFromCopy,
    Next,
    Step(u16),
    Strike(u16),
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum Reaction {
    Animation(u16),
    Ring(u16),
    ThumbScrews(u16),
    Sylvan(u16),
    Blessing(crate::catalog::book_of_blessings::Blessing),
    MobbedCourt(MobbedCourt),
    Fenvale(u16),
    Orb(u16),
}

impl Reaction {
    fn action(self) -> Action {
        match self {
            Self::Animation(source_id)
            | Self::Ring(source_id)
            | Self::Fenvale(source_id)
            | Self::Orb(source_id)
            | Self::ThumbScrews(source_id)
            | Self::Sylvan(source_id) => Action::OrderCastReaction { source_id },
            Self::Blessing(blessing) => Action::OrderCastReaction { source_id: blessing.book },
            Self::MobbedCourt(court) => court.action(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(untagged))]
enum OpposingReaction {
    Entity(u16),
    MobbedCourt(MobbedCourt),
}

impl OpposingReaction {
    fn action(self) -> Action {
        match self {
            Self::Entity(source_id) => Action::OrderCastReaction { source_id },
            Self::MobbedCourt(court) => court.action(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct MobbedCourt {
    sq: u8,
    entered_at: u32,
    controller: PlayerId,
    loss: u8,
}

impl MobbedCourt {
    fn capture(state: &GameState, card: CardId) -> SmallVec<[Self; 1]> {
        let mut silence=None;
        state.sites.iter().flatten().filter_map(|site| {
            let CasterLoses {elite,unique}=site.card.cast_reaction()? else {return None};
            let loss=match card.def().rarity {crate::cards::Rarity::Elite=>elite,crate::cards::Rarity::Unique=>unique,_=>0};
            if loss==0 || site.is_rubble || *silence.get_or_insert_with(||state.site_silence_mask())&bit(site.sq)!=0 || state.acid_rain_at(site.sq) {return None}
            Some(Self {sq:site.sq,entered_at:site.entered_at,controller:site.controller,loss})
        })
            .collect()
    }

    fn action(self) -> Action {
        Action::OrderCastSiteReaction { sq: self.sq }
    }

    fn resolve<const TRACE: bool>(
        self,
        state: &mut GameState,
        player: PlayerId,
        trace: &mut Vec<TraceHit>,
    ) {
        let Some(site) = state.sites.iter().flatten().find(|site| {
            matches!(site.card.cast_reaction(),Some(CasterLoses {..}))
                && !site.is_rubble
                && site.entered_at == self.entered_at
                && (self.entered_at != 0 || site.sq == self.sq)
        }) else {
            return;
        };
        if TRACE {
            trace.push(TraceHit {
                card: site.card,
                controller: self.controller,
                hook_kind: crate::effects::HookKind::SpellCast,
            });
        }
        #[cfg(feature = "ecs-replay")]
        crate::ecs::snapshot::cast_route(site.card, "Native", "MobbedCourt::resolve");
        crate::effects::lose_life_to_site(state, player, i16::from(self.loss));
    }
}

impl CastReactions {
    pub(crate) fn source_for(&self, state: &GameState, seat: PlayerId, reply: Action) -> Option<CardId> {
        if !self.progress.offers(seat)?.contains(&Choice::Reply(reply)) {
            return None;
        }
        let cast = self.progress.payload();
        match cast.stage {
            Stage::Fenvale => Some(cast.sources.caster_card),
            Stage::Bind(Reaction::Ring(id)) | Stage::Orb(id) =>
                state.artifacts.iter().find(|a| a.id == id).map(|a| a.card),
            Stage::Step(id) => Some(state.units[state.unit_index(id)?].card),
            _ => None,
        }
    }

    pub(crate) fn chooser(&self) -> Option<PlayerId> {
        self.waiting.then(|| self.progress.payload().chooser())
    }

    fn choices(&self, state: &GameState) -> SmallVec<[Action; 4]> {
        let cast = self.progress.payload();
        match cast.stage {
            Stage::Order => cast
                .sources
                .order
                .remaining()
                .iter()
                .copied().map(OpposingReaction::action)
                .collect(),
            Stage::OwnOrder => cast
                .own_order
                .remaining()
                .iter()
                .copied().map(Reaction::action)
                .collect(),
            Stage::Fenvale => fenvale_sites(state, &cast.sources)
                .map(|site| Action::ChooseSquare { sq: Some(site.sq) })
                .chain(std::iter::once(Action::ChooseSquare { sq: None }))
                .collect(),
            Stage::Bind(Reaction::Fenvale(_) | Reaction::Orb(_) | Reaction::ThumbScrews(_) | Reaction::Sylvan(_) | Reaction::Blessing(_) | Reaction::MobbedCourt(_)) => SmallVec::new(),
            Stage::Orb(id) => cast.orb_choices(state, id),
            Stage::Bind(Reaction::Ring(_)) => ring_targets(state, &cast.sources)
                .map(|target_id| Action::ChooseTarget {
                    target_id: Some(target_id),
                })
                .chain(std::iter::once(Action::ChooseTarget {
                    target_id: None,
                }))
                .collect(),
            Stage::Bind(Reaction::Animation(_)) => {
                std::iter::once(Action::AnimateAura { aura_id: None })
                    .chain(
                        forms::cast_animation_targets(
                            state,
                            cast.enchantress.unwrap(),
                            cast.reserve_units(),
                        )
                        .map(|id| Action::AnimateAura { aura_id: Some(id) }),
                    )
                    .collect()
            }
            Stage::Step(source_id) => {
                let Some((source, caster)) = units(state, source_id, &cast.sources) else {
                    return SmallVec::new();
                };
                closer_steps(state, source, caster)
                    .into_iter()
                    .map(|dest| Action::ChooseStep { dest: Some(dest) })
                    .collect()
            }
            Stage::Next | Stage::ReturnFromCopy | Stage::Strike(_) => SmallVec::new(),
        }
    }

    pub(crate) fn actions(&self, state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
        if self.chooser() == Some(player) {
            if let Some(offers) = self.progress.offers(player) {
                out.extend(offers.iter().copied().map(Choice::action));
            } else {
                out.extend(self.choices(state));
            }
        }
    }

    fn wait(mut self, state: &mut GameState) {
        let choices = self.choices(state).into_iter().map(Choice::Reply).collect();
        let chooser = self.progress.payload().chooser();
        self.progress = self.progress.ask(state, chooser, choices);
        self.waiting = true;
        state.cast_reactions = Some(Box::new(self));
    }
}

/// If there are no reactions, preserve the ordinary cast path and its frame layout.
pub(crate) fn start<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    magic: PreparedMagic,
    owner: PlayerId,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let ctx = magic.context();
    let Some(sources) = magic_sources(state, ctx, magic.single_declared_minion()) else { return false };
    sources.start::<TRACE, R>(state, ctx.controller, Payment::Magic(magic, owner), registry, trace);
    true
}

pub(crate) fn combat_sources(
    state: &mut GameState,
    (ctx, artifact): (crate::effects::EffectCtx, Option<u16>),
    declared_minion: Option<u16>,
) -> Option<Sources> {
    let mut sources = magic_sources(state, ctx, declared_minion)?;
    sources.artifact_caster = artifact;
    Some(sources)
}

fn magic_sources(
    state: &mut GameState,
    ctx: crate::effects::EffectCtx,
    declared_minion: Option<u16>,
) -> Option<Sources> {
    let player = ctx.controller;
    let sources = ctx.source_unit.and_then(|caster| Sources::for_caster(state, player, caster));
    let orbs = crate::catalog::orb::capture(state, ctx);
    let courts = MobbedCourt::capture(state, ctx.source_card);
    let blessings = crate::catalog::book_of_blessings::capture(state, player, ctx.source_unit, declared_minion);
    if sources.is_none() && orbs.is_empty() && courts.is_empty() && blessings.is_empty() {
        return None;
    }
    let mut sources = sources.unwrap_or_else(|| {
        let caster = ctx.source_unit.unwrap_or(0);
        let caster_card = state.unit_index(caster)
            .map_or(ctx.source_card, |index| state.units[index].physical_card());
        Sources::new(caster, caster_card, player)
    });
    for &(id, controller) in &orbs {
        if controller == sources.reactor {
            sources.order.push(OpposingReaction::Entity(id));
        }
    }
    sources.orbs = orbs;
    sources.blessings = blessings;
    sources.add_courts(courts);
    Some(sources)
}

pub(crate) fn permanent<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    caster: u16,
    card: CardId,
    paid: crate::casting::permanent::Paid,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if let Some(sources) = Sources::for_permanent(state, player, caster, card, paid.sylvan_sites()) {
        sources.start::<TRACE, R>(
            state,
            player,
            Payment::Permanent(paid, player),
            registry,
            trace,
        );
    } else {
        forms::cast::<TRACE, R>(
            state,
            player,
            forms::Spell::Permanent(paid),
            registry,
            trace,
        );
    }
}

pub(crate) fn collection<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    caster: u16,
    card: CardId,
    spell: forms::Spell,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if let Some(sources) = Sources::for_permanent(state, player, caster, card, spell.collection_sylvan_sites()) {
        sources.start::<TRACE, R>(
            state,
            player,
            Payment::Collection(spell, player),
            registry,
            trace,
        );
    } else {
        forms::cast::<TRACE, R>(state, player, spell, registry, trace);
    }
}

impl Sources {
    fn new(caster: u16, caster_card: CardId, player: PlayerId) -> Self {
        Self {
            caster,
            caster_card,
            reactor: 1 - player,
            rings: SmallVec::new(),
            thumb_screws: SmallVec::new(),
            sylvan: SmallVec::new(),
            blessings: SmallVec::new(),
            fenvale: false,
            order: TriggerOrder::default(),
            own_courts: SmallVec::new(),
            orbs: SmallVec::new(),
            artifact_caster: None,
        }
    }

    fn for_permanent(state: &GameState, player: PlayerId, caster: u16, card: CardId, sites: u32) -> Option<Self> {
        let sources = Self::for_spell(state, player, caster, false);
        let sylvan = if sites == 0 {
            SmallVec::new()
        } else {
            crate::catalog::sylvan_splendor::cast_sources(state, player, sites)
        };
        let courts = MobbedCourt::capture(state, card);
        if sylvan.is_empty() && courts.is_empty() {
            return sources;
        }
        let mut sources = if let Some(sources) = sources {
            sources
        } else if let Some(index) = state.unit_index(caster) {
            Self::new(caster, state.units[index].physical_card(), player)
        } else {
            let artifact = state.artifacts.iter().find(|row| row.id == caster)?;
            let mut sources = Self::new(caster, artifact.card, player);
            sources.artifact_caster = Some(caster);
            sources
        };
        sources.sylvan = sylvan;
        sources.add_courts(courts);
        Some(sources)
    }

    fn add_courts(&mut self, courts: SmallVec<[MobbedCourt; 1]>) {
        for court in courts {
            if court.controller == self.reactor {
                self.order.push(OpposingReaction::MobbedCourt(court));
            } else {
                self.own_courts.push(court);
            }
        }
    }

    pub(crate) fn for_caster(state: &GameState, player: PlayerId, caster: u16) -> Option<Self> {
        Self::for_spell(state, player, caster, true)
    }

    fn for_spell(state: &GameState, player: PlayerId, caster: u16, magic: bool) -> Option<Self> {
        let unit = &state.units[state.unit_index(caster)?];
        let caster_card = unit.physical_card();
        let fenvale =
            matches!(unit.card.cast_reaction(),Some(MayRepeatRiverGenesis {..})) && !unit.silenced && !unit.is_disabled();
        let reactor = 1 - player;
        let mut order = TriggerOrder::default();
        if magic {
            order.capture(&state.units, |unit| {
                (unit.controller == reactor && matches!(unit.card.cast_reaction(),Some(EnemyMagicApproachStrike {..}))
                    && !unit.silenced && !unit.is_disabled() && !unit.marked_for_death)
                    .then_some(OpposingReaction::Entity(unit.id))
            });
        }
        let granted = state.artifacts_modify(unit);
        let rings: SmallVec<_> = state
            .artifacts
            .iter()
            .filter(|_| granted)
            .filter(|artifact| {
                artifact.carried_by == Some(caster)
                    && matches!(artifact.card.cast_reaction(),Some(BearerMayDamageNearby {..}))
                    && !state.artifact_silenced_by_acid_rain(artifact)
            })
            .map(|artifact| (artifact.id,artifact.card))
            .collect();
        let thumb_screws = capture_thumb_screws(state, unit);
        order.capture(&thumb_screws, |&(id, controller)| {
            (controller == reactor).then_some(OpposingReaction::Entity(id))
        });
        (!order.remaining().is_empty() || !rings.is_empty() || !thumb_screws.is_empty() || fenvale).then_some(Self {
            rings,
            thumb_screws,
            fenvale,
            order,
            ..Self::new(caster, caster_card, player)
        })
    }

    pub(crate) fn dodge_roll<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        battle: Battle,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let player = 1 - self.reactor;
        self.start::<TRACE, R>(
            state,
            player,
            Payment::DodgeRoll(Box::new(battle)),
            registry,
            trace,
        );
    }

    pub(crate) fn valor<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        battle: Battle,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let player = 1 - self.reactor;
        self.start::<TRACE, R>(state, player, Payment::Valor(Box::new(battle)), registry, trace);
    }

    fn start<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        player: PlayerId,
        payment: Payment,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let reserve = usize::from(payment.reserves_unit());
        let enchantress = forms::animation_source(state, player)
            .map(|index| {
                let avatar = &state.units[index];
                (avatar.id, avatar.physical_card())
            })
            .filter(|&source| {
                forms::cast_animation_targets(state, source, reserve)
                    .next()
                    .is_some()
            });
        let animation_first = player == crate::turn::order::storyline_order(state.active_player)[0];
        let mut own_order = TriggerOrder::default();
        if let Some((id, _)) = enchantress {
            own_order.push(Reaction::Animation(id));
        }
        if self.fenvale {
            own_order.push(Reaction::Fenvale(self.caster));
        }
        for &(id,_) in &self.rings {
            own_order.push(Reaction::Ring(id));
        }
        own_order.capture(&self.thumb_screws, |&(id, controller)| {
            (controller == player).then_some(Reaction::ThumbScrews(id))
        });
        for &court in &self.own_courts {
            own_order.push(Reaction::MobbedCourt(court));
        }
        for &blessing in &self.blessings {
            own_order.push(Reaction::Blessing(blessing));
        }
        for &id in &self.sylvan {
            own_order.push(Reaction::Sylvan(id));
        }
        for &(id, controller) in &self.orbs {
            if controller == player {
                own_order.push(Reaction::Orb(id));
            }
        }
        let stage = if !animation_first {
            Stage::Order
        } else {
            Stage::OwnOrder
        };
        let progress = TurnProgress::new(
            state,
            Cast {
                payment: Some(payment),
                player,
                sources: self,
                enchantress,
                own_order,
                own_declared: VecDeque::new(),
                animation_first,
                stage,
                copy_targets: SmallVec::new(),
            },
        );
        let cursor = CastReactions {
            progress,
            waiting: false,
            advancing: false,
        };
        // Nested casts share the active cursor's allocation.
        if let Some(active) = state.cast_reactions.as_deref_mut() {
            state.cast_reaction_parents.push(std::mem::replace(active, cursor));
        } else {
            state.cast_reactions = Some(Box::new(cursor));
        }
        resume::<TRACE, R>(state, registry, trace);
    }

    fn caster<'a>(&self, state: &'a GameState) -> Option<&'a Unit> {
        let caster = &state.units[state.unit_index(self.caster)?];
        (caster.physical_card() == self.caster_card && !caster.marked_for_death).then_some(caster)
    }
}

impl Cast {
    fn chooser(&self) -> PlayerId {
        if matches!(
            self.stage,
            Stage::OwnOrder | Stage::Bind(_) | Stage::Fenvale | Stage::Orb(_)
        ) {
            self.player
        } else {
            self.sources.reactor
        }
    }

    fn reserve_units(&self) -> usize {
        usize::from(self.payment.as_ref().is_some_and(Payment::reserves_unit))
    }

    fn magic(&self) -> Option<(PreparedMagic, PlayerId)> {
        match self.payment.as_ref()? {
            Payment::Magic(spell, owner) => Some((*spell, *owner)),
            _ => None,
        }
    }

    fn orb_choices(&self, state: &GameState, id: u16) -> SmallVec<[Action; 4]> {
        let mut choices = SmallVec::new();
        if let Some((magic, _)) = self.magic()
            && let Some(orb) = crate::catalog::orb::live_source(state, id)
        {
            if self.copy_targets.is_empty() {
                choices.push(Action::ChooseCast { declaration: CastDeclaration::KeepTargets });
            }
            let card = magic.context().source_card;
            if let Some(extra) = crate::casting::costs::extra(card) {
                let caster = crate::casting::permanent::caster_at_artifact(state, self.player, orb);
                let sites = extra.domain == crate::casting::costs::ExtraDomain::OrderedSites;
                if sites || !self.copy_targets.is_empty() {
                    let (first, chosen) = if sites { (None, &self.copy_targets[..]) }
                        else { (Some(self.copy_targets[0]), &self.copy_targets[1..]) };
                    for id in extra.choices(state, &caster, first, chosen) {
                        choices.push(Action::ChooseCast {
                            declaration: CastDeclaration::New {
                                origin: None,
                                target: crate::engine::CastTarget::Magic {
                                    target_sq: sites.then_some(id as u8), target_unit: (!sites).then_some(id),
                                },
                            },
                        });
                    }
                    // A paid chain can lead to a dead end. Keeping the original remains legal.
                    if !sites && !self.copy_targets.is_empty() && choices.is_empty() {
                        choices.push(Action::ChooseCast { declaration: CastDeclaration::KeepTargets });
                    }
                    return choices;
                }
                if !crate::casting::costs::locked_targets(state, self.player, card).is_empty() {
                    // The same primary with a different secondary is also a new declaration.
                    crate::actions::magic_targets_at_origin(state, &caster, card, |target_sq, target_unit| {
                        choices.push(Action::ChooseCast {
                            declaration: CastDeclaration::New {
                                origin: None, target: crate::engine::CastTarget::Magic { target_sq, target_unit },
                            },
                        });
                    });
                    return choices;
                }
            }
            magic.orb_targets(state, orb, |target| {
                choices.push(Action::ChooseCast { declaration: CastDeclaration::New { origin: None, target } });
            });
        }
        choices
    }

    fn can_finish_spell(&self, state: &GameState) -> bool {
        if let Some((magic, _)) = self.magic()
            && let Some(caster) = magic.site_caster()
        {
            return caster.still_present(state, magic.context().controller);
        }
        if let Some(id) = self.sources.artifact_caster
            .or_else(|| self.magic().and_then(|(magic, _)| magic.artifact_caster()))
        {
            return state.artifacts.iter().any(|artifact| artifact.id == id);
        }
        self.sources.caster(state).is_some()
    }

    fn combat_copy(&self) -> Option<Battle> {
        match self.payment.as_ref()? {
            Payment::DodgeRoll(battle) | Payment::Valor(battle) => Some((**battle).clone()),
            _ => None,
        }
    }
}

impl Payment {
    fn reserves_unit(&self) -> bool {
        match self {
            Self::Permanent(paid, _) => paid.reserves_unit(),
            Self::Collection(..) => true,
            _ => false,
        }
    }

    fn finish<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        resolve: bool,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        match (self, resolve) {
            (Self::Magic(magic, owner), true) => {
                magic.resolve::<TRACE, R>(state, owner, registry, trace)
            }
            (Self::Magic(magic, owner), false) => magic.cancel(state, owner),
            (Self::Permanent(paid, player), true) => {
                paid.resolve_after_reactions::<TRACE, R>(state, player, registry, trace)
            }
            (Self::Permanent(paid, _), false) => paid.cancel(state),
            (Self::Collection(spell, player), true) => {
                spell.resolve::<TRACE, R>(state, player, registry, trace);
            }
            (Self::Collection(spell, _), false) => spell.cancel_collection_cast(state),
            (Self::DodgeRoll(battle), resolve) => {
                crate::combat::finish_dodge_roll_cast::<TRACE, R>(state, *battle, resolve, registry, trace);
            }
            (Self::Valor(battle), resolve) => {
                crate::combat::finish_valor_cast::<TRACE, R>(state, *battle, resolve, registry, trace);
            }
        }
    }
}

fn capture_thumb_screws(state: &GameState, avatar: &Unit) -> SmallVec<[(u16, PlayerId); 1]> {
    if !avatar.is_avatar {
        return SmallVec::new();
    }
    let wrap = state.edges_connected();
    state
        .artifacts
        .iter()
        .filter_map(|screws| {
            if !matches!(screws.card.cast_reaction(),Some(NearbyAvatarLoss {..}))
                || state.artifact_silenced_by_acid_rain(screws)
            {
                return None;
            }
            let at = Loc {
                sq: screws.sq,
                region: screws.region,
            };
            let area = nearby_mask(at.sq, wrap);
            let regions = regions_at(state, at);
            locations(state, avatar)
                .any(|part| area & bit(part.sq) != 0 && regions & regions_at(state, part) != 0)
                .then(|| {
                    (
                        screws.id,
                        state.artifact_controller(screws).unwrap_or(screws.owner),
                    )
                })
        })
        .collect()
}

fn resolve_thumb_screws<const TRACE: bool>(
    state: &mut GameState,
    source: u16,
    controller: PlayerId,
    sources: &Sources,
    trace: &mut Vec<TraceHit>,
) {
    let Some(card) = state
        .artifacts
        .iter()
        .find(|artifact| artifact.id == source && matches!(artifact.card.cast_reaction(),Some(NearbyAvatarLoss {..})))
        .map(|artifact| artifact.card)
    else {
        return;
    };
    let Some(avatar) = sources.caster(state).filter(|unit| unit.is_avatar) else {
        return;
    };
    let victim = avatar.controller;
    let Some(NearbyAvatarLoss {per_spell})=card.cast_reaction() else {return};
    let amount = i16::try_from(avatar.spells_cast_this_turn).unwrap_or(i16::MAX).saturating_mul(per_spell);
    if TRACE {
        trace.push(TraceHit {
            card,
            controller,
            hook_kind: crate::effects::HookKind::SpellCast,
        });
    }
    #[cfg(feature = "ecs-replay")]
    crate::ecs::snapshot::cast_route(card, "Native", "resolve_thumb_screws");
    crate::effects::lose_life_to_artifact(state, victim, amount);
}

fn fenvale_sites<'a>(
    state: &'a GameState,
    sources: &Sources,
) -> impl Iterator<Item = &'a crate::state::Site> {
    let wrap = state.edges_connected();
    let area = sources.caster(state).map_or(0, |caster| {
        let Some(MayRepeatRiverGenesis {diagonal})=caster.card.cast_reaction() else {return 0};
        locations(state, caster).fold(0, |area, at| area | if diagonal {nearby_mask(at.sq,wrap)} else {crate::grid::adjacent_area(at.sq,wrap)})
    });
    let eligible = area & !state.site_silence_mask();
    state.sites.iter().flatten().filter(move |site| {
        eligible & bit(site.sq) != 0
            && site.face_down.is_none()
            && !site.is_rubble
            && !state.acid_rain_at(site.sq)
            && crate::sites::river_genesis::seasonal(site.card)
    })
}

fn ring_target(state: &GameState, caster: &Unit, unit: &Unit) -> bool {
    !unit.marked_for_death && state.can_see_unit(caster, unit)
        && in_proximity(state, caster, unit, true)
}

fn ring_targets<'a>(state: &'a GameState, sources: &Sources) -> impl Iterator<Item = u16> + 'a {
    let caster = sources.caster(state);
    state.units.iter().filter_map(move |unit| ring_target(state, caster?, unit).then_some(unit.id))
}

fn resolve_ring<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: crate::effects::EffectCtx,
    ring: CardId,
    index: usize,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let player = ctx.controller;
    let target = state.units[index].id;
    let Some(BearerMayDamageNearby {damage,heal})=ring.cast_reaction() else {return};
    if TRACE {
        trace.push(TraceHit {
            card: ring,
            controller: player,
            hook_kind: crate::effects::HookKind::SpellCast,
        });
    }
    if state.units[index].controller != player && crate::effects::consume_ward(&mut state.units[index]) {
        crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
        return;
    }
    crate::damage::scripted::start_effect::<TRACE, R>(
        state, ctx, [(target, damage)],
        crate::damage::scripted::Return::HealOnDamage { player, target, minimum: 1, heal },
        registry, trace,
    );
}

fn units<'a>(state: &'a GameState, source: u16, sources: &Sources) -> Option<(&'a Unit, &'a Unit)> {
    let source = &state.units[state.unit_index(source)?];
    let caster = sources.caster(state)?;
    (!source.marked_for_death).then_some((source, caster))
}

fn anchor(unit: &Unit) -> Loc {
    Loc {
        sq: unit.sq,
        region: unit.region,
    }
}

pub(crate) fn distance(
    state: &GameState,
    source: &Unit,
    target: &Unit,
    terrain: TerrainMasks,
    start: Loc,
) -> Option<u8> {
    let mut goals = [0; 4];
    for location in locations(state, target) {
        for (region, mask) in goals.iter_mut().enumerate() {
            if regions_at(state, location) & (1 << region) != 0 {
                *mask |= bit(location.sq);
            }
        }
    }
    let mut visited = [0; 4];
    visited[start.region as usize] = bit(start.sq);
    let mut queue = VecDeque::from([(start, 0)]);
    while let Some((location, steps)) = queue.pop_front() {
        let part = at_anchor(source, location);
        if locations(state, &part).any(|at| goals[at.region as usize] & bit(at.sq) != 0) {
            return Some(steps);
        }
        for next in steps_from(state, &part, terrain) {
            let seen = &mut visited[next.region as usize];
            if *seen & bit(next.sq) == 0 {
                *seen |= bit(next.sq);
                queue.push_back((next, steps + 1));
            }
        }
    }
    None
}

pub(crate) fn closer_steps(state: &GameState, source: &Unit, caster: &Unit) -> SmallVec<[Loc; 4]> {
    let terrain = state.terrain_masks();
    let candidates: SmallVec<[Loc; 4]> = steps_from(state, source, terrain).collect();
    if candidates.is_empty() {
        return candidates;
    }
    let Some(remaining) = distance(state, source, caster, terrain, anchor(source)) else {
        return SmallVec::new();
    };
    candidates
        .into_iter()
        .filter(|&step| {
            distance(state, source, caster, terrain, step)
                .is_some_and(|steps| steps + 1 == remaining)
        })
        .collect()
}

fn step<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    source: u16,
    dest: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let path = MovePath::from_steps(&[dest]).expect("one representable reaction step");
    walk::<TRACE, R>(state, source, path, registry, trace);
}

/// Publish the cursor during reentrant effects so a child can park it, while
/// preventing the normal action tail from advancing the cursor too soon.
fn during_effect(
    state: &mut GameState,
    mut cursor: Box<CastReactions>,
    effect: impl FnOnce(&mut GameState),
) {
    let depth = state.cast_reaction_parents.len();
    let was_advancing = std::mem::replace(&mut cursor.advancing, true);
    state.cast_reactions = Some(cursor);
    effect(state);
    if let Some(parent) = state.cast_reaction_parents.get_mut(depth) {
        parent.advancing = was_advancing;
    } else if state.cast_reaction_parents.len() == depth
        && let Some(current) = state.cast_reactions.as_mut()
    {
        current.advancing = was_advancing;
    }
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let pending = state
        .cast_reactions
        .as_ref()
        .expect("cast reaction awaiting reply");
    if pending.chooser() != Some(player) || !pending.choices(state).contains(&action) {
        return Err("illegal cast reaction");
    }
    let pending = state.cast_reactions.as_mut().unwrap();
    if !pending.progress.accept_and_resume(player, Choice::Reply(action)) {
        return Err("illegal cast reaction");
    }
    let mut pending = state.cast_reactions.take().unwrap();
    pending.waiting = false;
    let payload = pending.progress.payload_mut();
    match (payload.stage, action) {
        (Stage::Order, Action::OrderCastReaction { .. } | Action::OrderCastSiteReaction { .. }) => {
            payload
                .sources
                .order
                .choose(|reaction| reaction.action() == action)
                .expect("validated reaction order");
        }
        (Stage::OwnOrder, Action::OrderCastReaction { .. } | Action::OrderCastSiteReaction { .. }) => {
            payload
                .own_order
                .choose(|reaction| reaction.action() == action)
                .expect("validated reaction order");
            payload.stage = Stage::Bind(payload.own_order.next_declared().unwrap());
        }
        (Stage::Bind(reaction @ Reaction::Animation(_)), Action::AnimateAura { aura_id })
        | (
            Stage::Bind(reaction @ Reaction::Ring(_)),
            Action::ChooseTarget { target_id: aura_id },
        ) => {
            payload.own_declared.push_back((reaction, aura_id));
            payload.stage = Stage::OwnOrder;
        }
        (Stage::Fenvale, Action::ChooseSquare { sq }) => {
            payload.stage = Stage::Next;
            if let Some(sq) = sq {
                let site = state.sites[usize::from(sq)].expect("validated River");
                if TRACE {
                    trace.push(TraceHit {
                        card: payload.sources.caster_card,
                        controller: player,
                        hook_kind: crate::effects::HookKind::SpellCast,
                    });
                }
                let ctx = crate::effects::EffectCtx {
                    source_card: site.card,
                    source_unit: None,
                    controller: player,
                    sq,
                    region: Region::Surface,
                    target_unit: None,
                    target_sq: None,
                };
                crate::sites::river_genesis::start::<TRACE>(state, &ctx, false, trace);
            }
        }
        (Stage::Orb(id), Action::ChooseCast { declaration }) => {
            let (magic, owner) = payload.magic().expect("Orb copies Magic");
            let mut target = match declaration {
                CastDeclaration::KeepTargets => None,
                CastDeclaration::New { origin: None, target } => Some(target),
                _ => unreachable!("copy origin fixed by the accepted prompt"),
            };
            let card = magic.context().source_card;
            if let Some(extra) = crate::casting::costs::extra(card) {
                let sites = extra.domain == crate::casting::costs::ExtraDomain::OrderedSites;
                let count = crate::casting::costs::locked_targets(state, payload.player, card).len();
                if let Some(crate::engine::CastTarget::Magic { target_sq, target_unit }) = target {
                    let chosen = if sites { target_sq.map(u16::from) } else { target_unit };
                    if let Some(chosen) = chosen {
                        payload.copy_targets.push(chosen);
                        if payload.copy_targets.len() < count + usize::from(!sites) {
                            pending.wait(state);
                            return Ok(());
                        }
                        target = if sites { None } else {
                            Some(crate::engine::CastTarget::Magic { target_unit: Some(payload.copy_targets.remove(0)), target_sq: None })
                        };
                    }
                } else {
                    payload.copy_targets.clear();
                }
            }
            payload.stage = Stage::ReturnFromCopy;
            let sites = std::mem::take(&mut payload.copy_targets);
            during_effect(state, pending, |state| {
                crate::catalog::orb::resolve::<TRACE, R>(
                    state,
                    id,
                    (magic, owner),
                    target,
                    &sites,
                    registry,
                    trace,
                );
            });
            resume::<TRACE, R>(state, registry, trace);
            return Ok(());
        }
        (Stage::Step(source), Action::ChooseStep { dest: Some(dest) }) => {
            payload.stage = Stage::Strike(source);
            during_effect(state, pending, |state| {
                step::<TRACE, R>(state, source, dest, registry, trace)
            });
            resume::<TRACE, R>(state, registry, trace);
            return Ok(());
        }
        _ => unreachable!("validated cast reaction"),
    }
    state.cast_reactions = Some(pending);
    resume::<TRACE, R>(state, registry, trace);
    Ok(())
}

pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    'resume: while state
        .cast_reactions
        .as_ref()
        .is_some_and(|pending| !pending.waiting && !pending.advancing)
    {
        let mut pending = state.cast_reactions.take().unwrap();
        loop {
            if state.phase == Phase::Over {
                state.cast_reactions = Some(pending);
                cancel::<TRACE, R>(state, registry, trace);
                return;
            }
            // A movement or strike can suspend for another effect. Keep the paid cast
            // until that effect and its settlement have returned.
            if state.death_flow.is_some()
                || Window::pending(state).is_some()
                || crate::catalog::rack::waiting_on_cast_reaction(state)
            {
                state.cast_reactions = Some(pending);
                return;
            }
            let cast = pending.progress.payload_mut();
            match cast.stage {
                Stage::Order => {
                    if !cast.sources.order.complete_if_forced() {
                        pending.wait(state);
                        return;
                    }
                    cast.stage = if !cast.animation_first {
                        Stage::OwnOrder
                    } else {
                        Stage::Next
                    };
                }
                Stage::OwnOrder => {
                    if !cast.own_order.complete_if_forced() {
                        pending.wait(state);
                        return;
                    }
                    cast.stage = if let Some(reaction) = cast.own_order.next_declared() {
                        Stage::Bind(reaction)
                    } else if !cast.animation_first {
                        Stage::Next
                    } else {
                        Stage::Order
                    };
                }
                Stage::Bind(reaction @ (Reaction::Fenvale(_) | Reaction::Orb(_) | Reaction::ThumbScrews(_) | Reaction::Sylvan(_) | Reaction::Blessing(_) | Reaction::MobbedCourt(_))) => {
                    // These triggers have no declaration target.
                    cast.own_declared.push_back((reaction, None));
                    cast.stage = Stage::OwnOrder;
                }
                Stage::Bind(_) | Stage::Fenvale => {
                    pending.wait(state);
                    return;
                }
                Stage::Orb(id) => {
                    if let Some(battle) = cast.combat_copy() {
                        cast.stage = Stage::Next;
                        if crate::catalog::orb::live_source(state, id).is_some() {
                            during_effect(state, pending, |state| {
                                crate::catalog::orb::combat_copy::<TRACE, R>(state, id, battle, registry, trace);
                            });
                            continue 'resume;
                        }
                        continue;
                    }
                    match cast.orb_choices(state, id).len() {
                        0 => cast.stage = Stage::Next,
                        1 => {
                            cast.stage = Stage::ReturnFromCopy;
                            let spell = cast.magic().expect("Orb copies Magic");
                            during_effect(state, pending, |state| {
                                crate::catalog::orb::resolve::<TRACE, R>(
                                    state,
                                    id,
                                    spell,
                                    None,
                                    &[],
                                    registry,
                                    trace,
                                );
                            });
                            continue 'resume;
                        }
                        _ => {
                            pending.wait(state);
                            return;
                        }
                    }
                }
                Stage::ReturnFromCopy => {
                    // A copy may have merely installed a continuation. Drive that child
                    // before starting the parent, including after an interrupt reply.
                    if crate::catalog::spell_sequences::copy_pending(state) {
                        during_effect(state, pending, |state| {
                            crate::catalog::spell_sequences::after_action::<TRACE, R>(state, registry, trace);
                        });
                        if crate::catalog::spell_sequences::copy_pending(state) { return; }
                        continue 'resume;
                    }
                    cast.stage = Stage::Next;
                }
                Stage::Next => {
                    if (cast.animation_first || cast.sources.order.declared_empty())
                        && let Some((reaction, target)) = cast.own_declared.pop_front()
                    {
                        match (reaction, target) {
                            (Reaction::Animation(_), Some(target)) => {
                                forms::resolve_animation::<TRACE>(
                                    state,
                                    cast.player,
                                    cast.enchantress.unwrap(),
                                    target,
                                    trace,
                                )
                            }
                            (Reaction::Ring(id), Some(target)) => {
                                let Some(&(_,source_card))=cast.sources.rings.iter().find(|(source,_)|*source==id) else {continue};
                                // The bearer owns the trigger. Recheck the bound pair after
                                // earlier reactions, before parking the cast cursor.
                                let Some(caster) = cast.sources.caster(state) else { continue };
                                let Some(index) = state.unit_index(target) else { continue };
                                if !ring_target(state, caster, &state.units[index]) { continue; }
                                // "Whenever this unit casts a spell, they may deal 1 damage": the unit deals it.
                                let ctx = crate::effects::EffectCtx {
                                    controller: cast.player,
                                    target_unit: Some(target),
                                    ..crate::effects::EffectCtx::from_unit(caster)
                                };
                                during_effect(state, pending, |state| {
                                    resolve_ring::<TRACE, R>(state, ctx, source_card, index, registry, trace)
                                });
                                continue 'resume;
                            }
                            (Reaction::Fenvale(_), _) => {
                                if fenvale_sites(state, &cast.sources).next().is_some() {
                                    cast.stage = Stage::Fenvale;
                                }
                            }
                            (Reaction::Orb(id), _) => cast.stage = Stage::Orb(id),
                            (Reaction::MobbedCourt(court), _) => {
                                court.resolve::<TRACE>(state, cast.player, trace);
                            }
                            (Reaction::Blessing(blessing), _) => {
                                blessing.resolve::<TRACE>(state, cast.player, trace);
                            }
                            (Reaction::Sylvan(id), _) => {
                                let player = cast.player;
                                during_effect(state, pending, |state| {
                                    crate::catalog::sylvan_splendor::resolve_draw::<TRACE>(state, id, player, trace);
                                });
                                continue 'resume;
                            }
                            (Reaction::ThumbScrews(id), _) => {
                                resolve_thumb_screws::<TRACE>(state, id, cast.player, &cast.sources, trace);
                            }
                            (_, None) => (),
                        }
                        continue;
                    }
                    let Some(reaction) = cast.sources.order.next_declared() else {
                        let resolve = cast.can_finish_spell(state);
                        let payment = cast.payment.take().unwrap();
                        pending.progress.finish();
                        if let Some(parent) = state.cast_reaction_parents.pop() {
                            *pending = parent;
                            during_effect(state, pending, |state| {
                                payment.finish::<TRACE, R>(state, resolve, registry, trace)
                            });
                        } else {
                            payment.finish::<TRACE, R>(state, resolve, registry, trace);
                        }
                        continue 'resume;
                    };
                    let source_id = match reaction {
                        OpposingReaction::Entity(id) => id,
                        OpposingReaction::MobbedCourt(court) => {
                            court.resolve::<TRACE>(state, cast.player, trace);
                            continue;
                        }
                    };
                    if cast.sources.orbs.iter().any(|&(id, _)| id == source_id) {
                        cast.stage = Stage::Orb(source_id);
                    } else if cast.sources.thumb_screws.iter().any(|&(id, _)| id == source_id) {
                        resolve_thumb_screws::<TRACE>(state, source_id, cast.sources.reactor, &cast.sources, trace);
                    } else if let Some((source, _)) = units(state, source_id, &cast.sources)
                        && matches!(source.card.cast_reaction(),Some(EnemyMagicApproachStrike {..}))
                    {
                        cast.stage = Stage::Step(source_id);
                    }
                }
                Stage::Step(source_id) => {
                    let steps = units(state, source_id, &cast.sources)
                        .map_or_else(SmallVec::new, |(source, caster)| {
                            closer_steps(state, source, caster)
                        });
                    match steps.as_slice() {
                        [] => cast.stage = Stage::Strike(source_id),
                        [dest] => {
                            cast.stage = Stage::Strike(source_id);
                            during_effect(state, pending, |state| {
                                step::<TRACE, R>(state, source_id, *dest, registry, trace)
                            });
                            continue 'resume;
                        }
                        _ => {
                            pending.wait(state);
                            return;
                        }
                    }
                }
                Stage::Strike(source_id) => {
                    cast.stage = Stage::Next;
                    if let Some((source, caster)) = units(state, source_id, &cast.sources)
                        && let Some(EnemyMagicApproachStrike {diagonal_strike})=source.card.cast_reaction()
                        && in_proximity(state, source, caster, diagonal_strike)
                    {
                        let caster = cast.sources.caster;
                        during_effect(state, pending, |state| {
                            crate::damage::scripted::start_strike::<TRACE, R>(
                                state, source_id, caster,
                                crate::damage::scripted::Return::CastReaction, registry, trace,
                            );
                        });
                        continue 'resume;
                    }
                }
            }
        }
    }
}

pub(crate) fn cancel<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    while let Some(mut pending) = state
        .cast_reactions
        .take()
        .map(|active| *active)
        .or_else(|| state.cast_reaction_parents.pop())
    {
        pending
            .progress
            .payload_mut()
            .payment
            .take()
            .unwrap()
            .finish::<TRACE, R>(state, false, registry, trace);
    }
}
