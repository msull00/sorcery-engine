use crate::cards::{CardId, Keywords};
use crate::effects::{HookKind, ScriptRegistry, TraceHit, lose_avatar_life};
use crate::ecs::death_frames::{DeathFrames, WaveStep};
use crate::ecs::lifecycle::{UnitDestination, extract_units_together, settle_marked_deaths, settle_marked_deaths_except};
use crate::engine::{Action, PromptReply, fire_deathrite};
use crate::generated_effects::CARD_IR;
use crate::grid::{Loc, Region, TerrainMasks, bit, nearby_mask};
use crate::stackvec::StackVec;
use crate::state::{GameState, Phase, PlayerId, Unit};
use crate::turn::order::TriggerOrder;
use crate::ecs::interrupt::Window;
use smallvec::SmallVec;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize), serde(untagged))]
pub(crate) enum DeathTrigger {
    Deathrite(Unit),
    EscrowedDeathrite { unit: Unit },
    RedirectDraw(Unit),
    Kill { effect: crate::catalog::warp::Effect, victim_id: u16 },
    AttackDraw { source: Unit, victim_id: u16, count: usize, optional: bool },
    UntapAttacker { source: Unit, victim_id: u16 },
    Artifact(crate::artifact_life::ArtifactDeath),
    Site(SiteDeath),
    Raid { source: Unit, victim_id: u16, defender: PlayerId, spells:usize },
}

impl DeathTrigger {
    pub(crate) fn pending_collection_access(&mut self) -> Option<&mut Option<bool>> {
        let Self::Site(effect) = self else { return None };
        let victim = effect.geistwood_victim?;
        (effect.collection_access.is_none()
            && crate::catalog::minion_turn_choices::banishes_from_collection(victim.card))
            .then_some(&mut effect.collection_access)
    }

    pub(crate) fn action(&self) -> Action {
        match *self {
            Self::Deathrite(unit) | Self::EscrowedDeathrite { unit } | Self::RedirectDraw(unit) => Action::OrderDeathrite { unit_id: unit.id },
            Self::Kill { effect, victim_id } => Action::OrderKillTrigger { source_id: effect.source_id, victim_id },
            Self::AttackDraw { source, victim_id,.. }
            | Self::UntapAttacker { source, victim_id }
            | Self::Raid { source, victim_id, .. } => Action::OrderKillTrigger { source_id: source.id, victim_id },
            Self::Artifact(effect) => Action::OrderArtifactDeathTrigger {
                artifact_id: effect.artifact_id, victim_id: effect.victim_id,
            },
            Self::Site(effect) => Action::OrderSiteDeathTrigger {
                sq: effect.source.sq, victim_id: effect.victim_id,
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct SiteDeath {
    source: crate::ecs::site_genesis::Occurrence,
    victim_id: u16,
    controller: PlayerId,
    victim_controller: PlayerId,
    /// The Geistwood: the victim's Genesis resolves as a Deathrite.
    geistwood_victim: Option<Unit>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    collection_access: Option<bool>,
}

impl SiteDeath {
    fn capture(state: &GameState, victim: Unit) -> impl Iterator<Item = Self> + '_ {
        let geistwood = crate::catalog::permanent_actions::geistwood_site(state, &victim).map(|site| Self {
            source: site.into(),
            victim_id: victim.id,
            controller: victim.controller,
            victim_controller: victim.controller,
            geistwood_victim: Some(victim),
            collection_access: None,
        });
        geistwood.into_iter().chain(Self::capture_purgatory(state, victim))
    }

    fn capture_purgatory(state: &GameState, victim: Unit) -> impl Iterator<Item = Self> + '_ {
        state.sites.iter().flatten().filter_map(move |site| {
            if !matches!(site.card.mortality(),Some(crate::generated_rule_permissions::Mortality::OnNearbyEvilDeath {..}))
                || site.is_rubble
                || state.site_is_silenced(site.sq)
                || state.acid_rain_at(site.sq)
                || !state.treats_as_evil(&victim, site.controller)
            {
                return None;
            }
            let area = nearby_mask(site.sq, state.edges_connected());
            let subsurface = subsurface_for_terrain(Region::Underground, site.sq, state.terrain_masks());
            [Region::Surface, subsurface]
                .into_iter()
                .any(|region| crate::ecs::geometry::overlaps_area(state, &victim, Loc { sq: site.sq, region }, area))
                .then_some(Self {
                    source: (*site).into(),
                    victim_id: victim.id,
                    controller: site.controller,
                    victim_controller: victim.controller,
                    geistwood_victim: None,
                    collection_access: None,
                })
        })
    }

    fn resolve<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        let Some(site) = self.source.find(state).filter(|site| !site.is_rubble) else {
            return;
        };
        if TRACE {
            trace.push(TraceHit {
                card: site.card, controller: self.controller,
                hook_kind: HookKind::SiteDeathTrigger { sq: site.sq, victim_id: self.victim_id },
            });
        }
        if let Some(victim) = self.geistwood_victim {
            if let Some(access) = self.collection_access {
                crate::catalog::minion_turn_choices::resolve_collection::<TRACE>(state, victim, access, trace);
            } else {
                crate::catalog::permanent_actions::fire_genesis_as_deathrite::<TRACE, R>(state, victim, registry, trace);
            }
            return;
        }
        if !state.avatar_protected_from_site(self.victim_controller)
            && let Some(crate::generated_rule_permissions::Mortality::OnNearbyEvilDeath { life }) =
                site.card.mortality()
        {
            lose_avatar_life(state, self.victim_controller, life);
        }
    }
}

pub(crate) fn loss_per_site<const TRACE: bool>(
    state: &mut GameState,
    unit: Unit,
    amount:i16,
    trace: &mut Vec<TraceHit>,
) {
    let wrap = state.edges_connected();
    let area = crate::ecs::geometry::locations(state, &unit)
        .fold(0, |area, at| area | nearby_mask(at.sq, wrap));
    let mut losses = [0; 2];
    for site in state.sites.iter().flatten() {
        if !site.is_rubble && area & bit(site.sq) != 0 {
            losses[usize::from(site.controller)] += amount;
        }
    }
    if TRACE {
        trace.push(TraceHit {
            card: unit.card, controller: unit.controller, hook_kind: HookKind::Deathrite,
        });
    }
    for (player, loss) in losses.into_iter().enumerate() {
        lose_avatar_life(state, player as PlayerId, loss);
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct DeathWave {
    pub(crate) orders: [TriggerOrder<DeathTrigger, 4>; 2],
}

impl DeathWave {
    fn new() -> Self {
        Self { orders: std::array::from_fn(|_| TriggerOrder::default()) }
    }

    fn capture_passive(&mut self, state: &GameState, victim: Unit) {
        for effect in crate::artifact_life::ArtifactDeath::capture(state, victim) {
            self.orders[usize::from(effect.controller)].push(DeathTrigger::Artifact(effect));
        }
        for effect in SiteDeath::capture(state, victim) {
            self.orders[usize::from(effect.controller)].push(DeathTrigger::Site(effect));
        }
    }

    fn pending(self) -> Option<Self> {
        self.orders.iter().any(|order| !order.remaining().is_empty()).then_some(self)
    }

    pub(crate) fn capture_escrowed_sacrifice<R: ScriptRegistry>(
        state: &GameState, victim: Unit, registry: &R,
    ) -> Option<Self> {
        let mut wave = Self::new();
        if has_deathrite(state, victim, registry) {
            wave.orders[usize::from(victim.controller)].push(DeathTrigger::EscrowedDeathrite { unit: victim });
        }
        wave.capture_passive(state, victim);
        wave.pending()
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub(crate) enum Continuation {
    Wave(Box<crate::catalog::wave_of_eviction::AfterPush>),
    MovementSpellAfterFire(Box<crate::movement::spell::AfterFire>),
    Pact(crate::catalog::pact::Pact),
    StartTriggers(Box<crate::turn::start::StartTriggers>),
    EndTriggers(Box<crate::turn::end::EndTriggers>),
    AfterTurn,
    AdvanceTurn,
    StartTurn,
    Combat(Box<crate::combat::Continuation>),
    MoveAttack(crate::engine::MoveAttack),
    Walk(crate::movement::Walk),
    Blink,
    Projectile { id: crate::ecs::frame::FrameId, flow: crate::combat::projectile::ProjectileFlow },
    DeclaredDraw(Box<crate::resolution::declared_draw::DeclaredDraw>),
    Program(Box<crate::ecs::program::ProgramFrame>),
    ElderRuins(crate::collection::ElderRuins),
    #[cfg_attr(feature = "serde", serde(rename = "Sinkhole"))]
    SiteSacrifice { card: CardId, owner: PlayerId },
    SiteGenesis(Box<crate::ecs::site_genesis::SiteGenesis>),
    MagicFinalZone(crate::unit_magic::FinalZone),
    Detonate(crate::catalog::detonate::Explosion),
    SummonEntries(crate::summon::EntryBatch),
    AuraExpiry(u16),
    TeleportArrivals(Box<crate::catalog::cage::Arrivals>),
    WaterTeleport(crate::catalog::water_avatar::Teleport),
    RackExpansion,
    ForcedMovement(Box<crate::movement::forced::ForcedMovement>),
}

/// A turn can be waiting for an effect which itself owns the settlement
/// caller (combat, entry or a spell). Keep its root across every child return.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum OuterTurn {
    Start(Box<crate::turn::start::StartTriggers>),
    End(Box<crate::turn::end::EndTriggers>),
}
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct LocalCaller {
    #[cfg_attr(feature = "serde", serde(skip))]
    owner: Option<crate::ecs::frame::FrameId>,
    wave: crate::ecs::frame::FrameId,
    retained_deaths: StackVec<u16, 40>,
    crossing_declaration: bool,
    continuation: Continuation,
}

/// An interrupt can pause both an inner effect and each enclosing
/// operation, e.g. a walk during a summon during a Deathrite.
#[derive(Clone, Debug)]
pub(crate) struct ExecutingWave {
    wave: crate::ecs::frame::FrameId,
    callers: Vec<LocalCaller>,
}

pub(crate) fn executing_wave(state: &GameState) -> bool {
    state.executing_death_wave.is_some()
}

pub(crate) fn local_caller_pending(state: &GameState) -> bool {
    state.executing_death_wave.as_ref().is_some_and(|active| !active.callers.is_empty())
}

#[derive(Clone, Debug)]
pub(crate) struct DeathFlow {
    local_callers: Vec<LocalCaller>,
    // Finishing a draw can start an entry batch which itself opens a
    // deathrite. Unwind the outer operations in the order they suspended.
    outer_callers: Vec<(crate::ecs::frame::FrameId, Continuation)>,
    frames: DeathFrames,
    scan_pending: bool,
    crossing_declaration: bool,
    placement_credit: Option<crate::catalog::warp::StrikeCredit>,
    pub(crate) site_summons: Option<crate::cemetery::SiteSummons>,
    pub(crate) finish_site_play: bool,
    pub(crate) outer_turn: Option<OuterTurn>,
}

#[cfg(feature = "serde")]
impl serde::Serialize for DeathFlow {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;

        let field_count = 4
            + usize::from(!self.outer_callers.is_empty())
            + usize::from(self.site_summons.is_some())
            + usize::from(self.placement_credit.is_some())
            + usize::from(self.outer_turn.is_some())
            + usize::from(self.crossing_declaration)
            + usize::from(!self.local_callers.is_empty());
        let mut record = serializer.serialize_struct("DeathFlow", field_count)?;
        if !self.outer_callers.is_empty() {
            record.serialize_field("outer_callers", &self.outer_callers)?;
        }
        if !self.local_callers.is_empty() {
            record.serialize_field("local_callers", &self.local_callers)?;
        }
        if let Some(credit) = &self.placement_credit {
            record.serialize_field("placement_credit", credit)?;
        }
        record.serialize_field("frames", &self.frames)?;
        if let Some(turn) = &self.outer_turn {
            record.serialize_field("outer_turn", turn)?;
        }
        record.serialize_field("scan_pending", &self.scan_pending)?;
        if self.crossing_declaration {
            record.serialize_field("crossing_declaration", &true)?;
        }
        if self.projectile().is_some() {
            #[derive(serde::Serialize)]
            #[serde(tag = "variant")]
            enum ArchivedCaller {
                ProjectileFlow,
            }
            record.serialize_field("continuation", &ArchivedCaller::ProjectileFlow)?;
        } else {
            record.serialize_field("continuation", &self.logical_continuation())?;
        }
        if let Some(summons) = &self.site_summons {
            record.serialize_field("site_summons", summons)?;
        }
        record.serialize_field("finish_site_play", &self.finish_site_play)?;
        record.end()
    }
}

impl DeathFlow {
    pub(crate) fn draw(&self) -> Option<&crate::resolution::draw::DrawFlow> {
        self.frames.draw()
    }

    pub(crate) fn draw_mut(&mut self) -> Option<&mut crate::resolution::draw::DrawFlow> {
        self.frames.draw_mut()
    }

    pub(crate) fn draw_player(&self) -> Option<PlayerId> {
        self.frames.draw()?;
        self.frames.chooser()
    }

    pub(crate) fn draw_choices(&self, player: PlayerId) -> Option<impl Iterator<Item = u16> + '_> {
        self.frames.draw()?;
        Some(self.frames.unit_offers(player))
    }

    pub(crate) fn take_draw(&mut self, player: PlayerId, unit_id: u16) -> Result<Box<crate::resolution::draw::DrawFlow>, &'static str> {
        self.frames.take_draw(player, unit_id)
    }

    pub(crate) fn random(&self) -> Option<crate::random::Continuation> {
        self.frames.random()
    }

    pub(crate) fn random_chooser(&self) -> PlayerId {
        self.frames.chooser().expect("pending random choice")
    }

    pub(crate) fn random_choices(&self, player: PlayerId) -> impl Iterator<Item = crate::random::RandomChoice> + '_ {
        self.frames.random_offers(player)
    }

    pub(crate) fn take_random(&mut self, player: PlayerId, choice: crate::random::RandomChoice) -> Result<crate::random::Continuation, &'static str> {
        self.frames.take_random(player, choice)
    }

    pub(crate) fn logical_continuation(&self) -> Option<&Continuation> {
        self.frames.logical_caller()
    }

    pub(crate) fn has_caller(&self) -> bool {
        self.frames.has_caller()
    }

    pub(crate) fn projectile(&self) -> Option<&crate::combat::projectile::ProjectileFlow> {
        self.frames.projectile()
    }

    fn new(state: &GameState) -> Self {
        Self {
            frames: DeathFrames::new(state.frame_ids),
            local_callers: Vec::new(),
            outer_callers: Vec::new(),
            scan_pending: false,
            crossing_declaration: false,
            placement_credit: None,
            site_summons: None,
            finish_site_play: false,
            outer_turn: None,
        }
    }

    fn checkpoint(&self, state: &mut GameState) {
        state.frame_ids.merge(self.frames.ids());
    }

    pub(crate) fn response_window(&self) -> Option<Window> {
        self.frames.response_window()
    }

    pub(crate) fn validate_reply(&self, state: &GameState, seat: PlayerId, action: Action) -> Result<(), &'static str> {
        let frames = &self.frames;
        if frames.response_window() == Some(Window::Draw) && frames.chooser() != Some(seat) {
            return Err("waiting for the active player");
        }
        if frames.response_window() != Window::pending(state)
            || !frames.order_offers(seat).any(|candidate| candidate == action)
        {
            return Err("invalid interrupt response");
        }
        Ok(())
    }

    pub(crate) fn returned<const TRACE: bool, R: ScriptRegistry>(
        mut self, state: &mut GameState, seat: PlayerId, action: Action,
        registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        self.frames.accept_response(seat, action);
        if let Some(window) = Window::pending(state) {
            self.frames.interrupt_finished();
            self.suspend_interrupt(state, window);
        } else {
            advance::<TRACE, R>(state, self, registry, trace);
        }
    }

    fn suspend_interrupt(mut self, state: &mut GameState, window: Window) {
        self.scan_pending = true;
        let parked = match window {
            Window::Draw => park_draw(state, &mut self.frames),
            Window::Random => park_random(state, &mut self.frames),
            _ => false,
        };
        if !parked {
            self.frames.sync_ids(state.frame_ids);
            self.frames.wait_for_response(window, state);
        }
        self.checkpoint(state);
        state.death_flow = Some(Box::new(self));
    }

    pub(crate) fn begin_local_callback(&self, state: &mut GameState) {
        if let Some(wave) = self.frames.callback_owner() {
            assert!(state.executing_death_wave.is_none(), "one executing death wave owns callback dispatch");
            state.executing_death_wave = Some(Box::new(ExecutingWave { wave, callers: Vec::new() }));
        }
    }

    pub(crate) fn end_local_callback(&mut self, state: &mut GameState) {
        let Some(wave) = self.frames.callback_owner() else {
            return;
        };
        let active = state.executing_death_wave.take().expect("executing death wave");
        assert_eq!(active.wave, wave, "the owning wave remains active during callback dispatch");
        // Operations suspend innermost first. Reverse just this callback
        // so its child resumes first, above any earlier suspended parent.
        self.local_callers.extend(active.callers.into_iter().rev());
    }

    fn ready_local_caller(&self) -> Option<&LocalCaller> {
        let caller = self.local_callers.last()?;
        (Some(caller.wave) == self.frames.callback_owner()).then_some(caller)
    }

    fn push(&mut self, state: &GameState, wave: DeathWave) {
        self.frames.sync_ids(state.frame_ids);
        self.frames.push(wave);
    }

    fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub(crate) fn player(&self) -> Option<PlayerId> {
        self.frames.chooser()
    }

    pub(crate) fn actions(&self, player: PlayerId, out: &mut Vec<Action>) {
        out.extend(self.frames.order_offers(player));
    }

    fn next(&mut self, state: &GameState) -> WaveStep {
        self.frames.sync_ids(state.frame_ids);
        self.frames.next(state)
    }

}

pub(crate) fn suspend_combat(
    state: &mut GameState,
    owner: crate::ecs::frame::FrameId,
    combat: crate::combat::Continuation,
) {
    attach_caller(state, Some(owner), Continuation::Combat(Box::new(combat)));
}

/// A synchronous operation needs its own frame only when settlement blocks.
pub(crate) fn suspend_step(state: &mut GameState, step: Continuation) {
    let owner = state.frame_ids.allocate_frame().expect("available settlement caller ID");
    attach_caller(state, Some(owner), step);
}

pub(crate) fn attach_caller(
    state: &mut GameState,
    owner: Option<crate::ecs::frame::FrameId>,
    continuation: Continuation,
) {
    if state.death_flow.is_none()
        && let Some(active) = state.executing_death_wave.as_mut()
    {
        let mut retained_deaths = StackVec::new();
        for unit in state.realm.units.iter().filter(|unit| unit.marked_for_death || unit.defer_death_retry) {
            retained_deaths.push(unit.id);
        }
        // Only the crossing itself defers the scan until the declared
        // walls have acted. A waiting parent resumes after that scan.
        let crossing_declaration = active.callers.is_empty() && state.wall_crossing_order.is_some();
        active.callers.push(LocalCaller {
            owner, wave: active.wave, retained_deaths, crossing_declaration, continuation,
        });
    } else {
        let owner = owner.unwrap_or_else(|| {
            state.frame_ids
                .allocate_frame().expect("available settlement caller ID")
        });
        suspend_caller(state, owner, continuation);
    }
}

pub(crate) fn suspend_caller(
    state: &mut GameState,
    owner: crate::ecs::frame::FrameId,
    continuation: Continuation,
) {
    let flow = state.death_flow.as_mut().expect("caller waits on a death settlement");
    if flow.has_caller() {
        flow.outer_callers.push((owner, continuation));
        return;
    }
    let ids = &mut state.frame_ids;
    let frames = &mut flow.frames;
    let settlement = frames.settlement_id().unwrap_or_else(|| {
        ids.allocate_frame().expect("available settlement frame ID")
    });
    frames.sync_ids(*ids);
    frames.suspend_caller(owner, settlement, continuation);
}

pub(crate) fn settle<const TRACE: bool, R: ScriptRegistry>(state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>, credit: Option<&crate::catalog::warp::StrikeCredit>) {
    if state.settling_deaths { return; }
    if state.phase != Phase::Over && crate::ecs::forms::settle_edges(state) {
        wait_for_arrival(state);
        state.death_flow.as_mut().expect("placement interrupt").placement_credit = credit.cloned();
        return;
    }
    state.settling_deaths = true;
    if state.phase == Phase::Over {
        advance::<TRACE, R>(state, DeathFlow::new(state), registry, trace);
        return;
    }
    let (changed, wave) = mark_wave::<TRACE, R>(state, registry, trace, credit);
    if !changed {
        state.settling_deaths = false;
        state.cremating = false;
        return;
    }
    let mut flow = DeathFlow::new(state);
    if let Some(wave) = wave {
        flow.push(state, wave);
    } else {
        cleanup(state);
    }
    advance::<TRACE, R>(state, flow, registry, trace);
}

/// An arrival hook may ask before the first state-based scan. Create the
/// settlement root now so the walk or defense can adopt it as its child.
pub(crate) fn wait_for_arrival(state: &mut GameState) -> bool {
    if state.settling_deaths {
        return state.death_flow.is_some() || (executing_wave(state) && Window::pending(state).is_some());
    }
    let Some(window) = Window::pending(state) else { return false };
    state.settling_deaths = true;
    let mut flow = DeathFlow::new(state);
    flow.frames.start_settlement();
    flow.suspend_interrupt(state, window);
    true
}

/// Give the movement caller its usual response custody without settling the
/// relocated units before any declared wall damage resolves.
pub(crate) fn wait_for_crossing_order(state: &mut GameState) {
    if executing_wave(state) {
        return;
    }
    debug_assert!(state.death_flow.is_none());
    state.settling_deaths = true;
    let mut flow = DeathFlow { crossing_declaration: true, ..DeathFlow::new(state) };
    flow.frames.start_settlement();
    flow.suspend_interrupt(state, Window::WallCrossing);
}

pub(crate) fn settle_elder_ruins<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    wave: Option<DeathWave>,
    continuation: crate::collection::ElderRuins,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    debug_assert!(!state.settling_deaths);
    state.settling_deaths = true;
    let mut flow = DeathFlow::new(state);
    flow.frames.start_collection(continuation);
    if let Some(wave) = wave {
        flow.push(state, wave);
    }
    advance::<TRACE, R>(state, flow, registry, trace);
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let (Action::ChoosePayment { .. }
        | Action::OrderDeathrite { .. }
        | Action::ChooseKillDraw { .. }
        | Action::OrderKillTrigger { .. }
        | Action::OrderArtifactDeathTrigger { .. }
        | Action::OrderSiteDeathTrigger { .. }) = action
    else {
        return Err("declare a Deathrite order");
    };
    let pending = state.death_flow.as_mut().expect("death order pending");
    pending.frames.choose(player, action)?;
    if let Action::ChoosePayment { pay: true } = action {
        state.record_mana_spent(player, u16::from(crate::collection::access_cost(state)));
    }
    let pending = *state.death_flow.take().unwrap();
    advance::<TRACE, R>(state, pending, registry, trace);
    Ok(())
}

pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>) {
    let Some(pending) = state.death_flow.take() else { return; };
    advance::<TRACE, R>(state, *pending, registry, trace);
}

fn park_draw(state: &mut GameState, frames: &mut DeathFrames) -> bool {
    if state.declared_draw.is_some()
        || !state.draw_flow.as_deref().is_some_and(crate::resolution::draw::PendingDraw::has_staged_choices)
    {
        return false;
    }
    frames.sync_ids(state.frame_ids);
    let (draw, chooser, domain) = state.draw_flow.take().expect("pending draw").into_staged();
    frames.wait_for_draw(Box::new(draw), chooser, domain);
    state.frame_ids = frames.ids();
    true
}

pub(crate) fn park_resumed_draw(state: &mut GameState) {
    if state.draw_flow.is_none() { return; }
    let Some(mut flow) = state.death_flow.take() else { return };
    if flow.frames.has_ready_draw() {
        park_draw(state, &mut flow.frames);
    }
    state.death_flow = Some(flow);
}

fn park_random(state: &mut GameState, frames: &mut DeathFrames) -> bool {
    use crate::random::RandomPrompt;

    let Some((chooser, continuation, choices)) =
        RandomPrompt::take_for_settlement(&mut state.random_prompt)
    else {
        return false;
    };
    frames.sync_ids(state.frame_ids);
    frames.wait_for_random(chooser, continuation, choices);
    state.frame_ids = frames.ids();
    true
}

pub(crate) fn park_resumed_random(state: &mut GameState) {
    if state.random_prompt.is_none() { return; }
    let Some(mut flow) = state.death_flow.take() else { return };
    if flow.frames.has_random_slot() {
        park_random(state, &mut flow.frames);
    }
    state.death_flow = Some(flow);
}

pub(crate) fn resume_after_interrupt<const TRACE: bool, R: ScriptRegistry>(state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>) {
    if !state.death_flow.as_ref().is_some_and(|flow| flow.scan_pending) { return; }
    if let Some(window) = Window::pending(state) {
        // A native child may have returned into a different kind of prompt.
        // A re-parked draw/random choice already has its own decision.
        if state.death_flow.as_ref().is_some_and(|flow| flow.frames.chooser().is_none())
        {
            let mut flow = state.death_flow.take().unwrap();
            flow.frames.interrupt_finished();
            flow.suspend_interrupt(state, window);
        }
        return;
    }
    resume::<TRACE, R>(state, registry, trace);
}

fn finish_canceled<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    continuation: &Continuation,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    match continuation {
        Continuation::SiteGenesis(_) => {
            crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
        }
        Continuation::ElderRuins(continuation) => continuation.resume(state),
        Continuation::AuraExpiry(id) => crate::turn::aura::remove(state, *id),
        Continuation::MagicFinalZone(zone) => zone.transfer(state),
        Continuation::Detonate(explosion) => explosion.cancel(state),
        Continuation::Program(frame) => frame.finish(state),
        Continuation::Pact(pact) => pact.finish_spell(state),
        Continuation::DeclaredDraw(draw) => draw.finish_canceled(state),
        Continuation::Combat(combat) => combat.finish_canceled(state),
        Continuation::MovementSpellAfterFire(movement) => movement.finish_spell(state),
        Continuation::Wave(after) => after.finish_canceled(state),
        Continuation::ForcedMovement(movement) => movement.finish_canceled(state),
        Continuation::SummonEntries(batch) => batch.finish_canceled(state),
        Continuation::TeleportArrivals(arrivals) => arrivals.finish_canceled(state),
        Continuation::SiteSacrifice { card, owner } => {
            state.put_in_cemetery(*owner, *card);
        }
        _ => {}
    }
}

fn resume_caller<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    owner: Option<crate::ecs::frame::FrameId>,
    continuation: Continuation,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    match continuation {
        Continuation::Wave(after_push) => after_push.resume::<TRACE, R>(state, registry, trace),
        Continuation::MovementSpellAfterFire(after_fire) => after_fire.resume::<TRACE, R>(state, registry, trace),
        Continuation::Pact(pact) => pact.start_draw(state),
        Continuation::StartTriggers(pending) => crate::turn::start::resolve::<TRACE, R>(state, *pending, registry, trace),
        Continuation::EndTriggers(pending) => crate::turn::end::advance::<TRACE, R>(state, *pending, registry, trace),
        Continuation::AfterTurn => crate::engine::finish_after_turn::<TRACE, R>(state, owner, registry, trace),
        Continuation::AdvanceTurn => crate::engine::advance_turn::<TRACE, R>(state, registry, trace),
        Continuation::StartTurn => crate::engine::start_turn::<TRACE, R>(state, registry, trace),
        Continuation::Combat(combat) => combat.resume::<TRACE, R>(state, registry, trace),
        Continuation::MoveAttack(movement) => movement.resume::<TRACE, R>(state, registry, trace),
        Continuation::Walk(walk) => walk.finish::<TRACE, R>(state, registry, trace),
        Continuation::Blink => crate::catalog::blink::resume::<TRACE, R>(state, registry, trace),
        Continuation::Projectile { id, flow } => crate::combat::projectile::resume_after_deaths::<TRACE, R>(state, id, flow, registry, trace),
        Continuation::DeclaredDraw(draw) => crate::resolution::declared_draw::complete::<TRACE, R>(state, *draw, registry, trace),
        Continuation::Program(frame) => frame.resume::<TRACE, R>(state, registry, trace),
        Continuation::ElderRuins(continuation) => continuation.resume(state),
        Continuation::MagicFinalZone(zone) => zone.transfer(state),
        Continuation::Detonate(explosion) => explosion.resolve::<TRACE, R>(state, registry, trace),
        Continuation::SiteSacrifice { card, owner } => {
            state.put_in_cemetery(owner, card);
        }
        Continuation::SiteGenesis(genesis) => {
            state.site_genesis = Some(genesis);
            crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
        }
        Continuation::SummonEntries(batch) => {
            batch.resume::<TRACE, R>(state, registry, trace);
        }
        Continuation::AuraExpiry(id) => crate::turn::aura::remove(state, id),
        Continuation::TeleportArrivals(arrivals) => {
            arrivals.resume::<TRACE, R>(state, registry, trace);
        }
        Continuation::WaterTeleport(teleport) => {
            teleport.resume::<TRACE, R>(state, registry, trace);
        }
        Continuation::RackExpansion => crate::catalog::rack::resume::<TRACE, R>(state, registry, trace),
        Continuation::ForcedMovement(movement) => movement.resume::<TRACE, R>(state, registry, trace),
    }
}

fn advance<const TRACE: bool, R: ScriptRegistry>(state: &mut GameState, mut flow: DeathFlow, registry: &R, trace: &mut Vec<TraceHit>) {
    loop {
        if state.phase == Phase::Over {
            flow.checkpoint(state);
            cleanup(state);
            state.settling_deaths = false;
            crate::resolution::draw::clear_pending_draws(state);
            crate::combat::projectile::cancel(state);
            if let Some(projectile) = flow.projectile() {
                projectile.transfer_spell(state);
            }
            for caller in flow.local_callers.iter().rev() {
                finish_canceled::<TRACE, R>(state, &caller.continuation, registry, trace);
            }
            if let Some(continuation) = flow.logical_continuation() {
                finish_canceled::<TRACE, R>(state, continuation, registry, trace);
            }
            for (_, caller) in flow.outer_callers {
                finish_canceled::<TRACE, R>(state, &caller, registry, trace);
            }
            if flow.finish_site_play {
                crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
            }
            return;
        }
        if flow.scan_pending {
            flow.scan_pending = false;
            flow.frames.interrupt_finished();
            if !flow.crossing_declaration
                && !flow.ready_local_caller().is_some_and(|caller| caller.crossing_declaration) {
                let credit = flow.placement_credit.take();
                let (changed, nested) = mark_wave::<TRACE, R>(state, registry, trace, credit.as_ref());
                if let Some(nested) = nested { flow.push(state, nested); }
                else if changed && flow.is_empty() { cleanup(state); }
            }
        }
        if flow.ready_local_caller().is_some() {
            let caller = flow.local_callers.pop().expect("ready local death return");
            if !caller.crossing_declaration {
                settle_marked_deaths_except(state, &caller.retained_deaths)
                    .expect("nested death cleanup must preserve world invariants");
                let (changed, nested) = mark_wave::<TRACE, R>(state, registry, trace, None);
                if changed {
                    flow.local_callers.push(caller);
                    if let Some(nested) = nested {
                        flow.push(state, nested);
                    }
                    continue;
                }
            }
            flow.checkpoint(state);
            flow.begin_local_callback(state);
            resume_caller::<TRACE, R>(state, caller.owner, caller.continuation, registry, trace);
            flow.end_local_callback(state);
            if state.phase != Phase::Over {
                if let Some(window) = Window::pending(state) {
                    flow.suspend_interrupt(state, window);
                    return;
                }
                let (_, nested) = mark_wave::<TRACE, R>(state, registry, trace, None);
                if let Some(nested) = nested {
                    flow.push(state, nested);
                }
            }
            continue;
        }
        if flow.is_empty() {
            if matches!(flow.logical_continuation(), Some(Continuation::ElderRuins(_)))
                && crate::ecs::forms::settle_edges(state)
            {
                flow.suspend_interrupt(state, Window::pending(state).expect("placement choice"));
                return;
            }
            let (changed, wave) = if flow.crossing_declaration {
                (false, None)
            } else {
                mark_wave::<TRACE, R>(state, registry, trace, None)
            };
            if !changed {
                flow.checkpoint(state);
                state.settling_deaths = false;
                if let Some((owner, continuation)) = flow.frames.return_to_caller() {
                    resume_caller::<TRACE, R>(state, Some(owner), continuation, registry, trace);
                }
                for (owner, caller) in flow.outer_callers {
                    if state.phase == Phase::Over {
                        finish_canceled::<TRACE, R>(state, &caller, registry, trace);
                    } else if state.death_flow.is_some() || wait_for_arrival(state) {
                        attach_caller(state, Some(owner), caller);
                    } else {
                        resume_caller::<TRACE, R>(state, Some(owner), caller, registry, trace);
                    }
                }
                if let Some(summons) = flow.site_summons {
                    summons.resume(state);
                }
                if flow.finish_site_play {
                    crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
                }
                if state.phase != Phase::Over {
                    match flow.outer_turn {
                        Some(OuterTurn::Start(turn)) => turn.after_child::<TRACE, R>(state, registry, trace),
                        Some(OuterTurn::End(turn)) => turn.after_child::<TRACE, R>(state, registry, trace),
                        None => {}
                    }
                }
                return;
            }
            if let Some(wave) = wave { flow.push(state, wave); }
            else { cleanup(state); continue; }
        }
        match flow.next(state) {
            WaveStep::Waiting => {
                flow.checkpoint(state);
                state.death_flow = Some(Box::new(flow));
                return;
            }
            WaveStep::Fire(DeathTrigger::Kill { effect, victim_id }) => {
                if let Some(slot) = state.unit_index(effect.unit_id) {
                    state.untap_at(slot);
                    if TRACE {
                        trace.push(TraceHit { card: effect.card, controller: effect.controller,
                            hook_kind: HookKind::KillTrigger { source_id: effect.source_id, victim_id } });
                    }
                }
            }
            WaveStep::Fire(DeathTrigger::Raid { source, defender, spells,.. }) => {
                if state.unit_index(source.id).is_some() {
                    crate::catalog::plunder::discard::<TRACE>(state, source.card, defender, spells, trace);
                }
            }
            WaveStep::Fire(DeathTrigger::AttackDraw { source, victim_id, count, .. }) => {
                if state.unit_index(source.id).is_some() {
                    crate::engine::draw_spellbook(state, source.controller, count);
                    TraceHit::record::<TRACE>(trace, source.card, source.controller,
                        HookKind::KillTrigger { source_id: source.id, victim_id });
                }
            }
            WaveStep::Fire(DeathTrigger::UntapAttacker { source, victim_id }) => {
                if let Some(slot) = state.unit_index(source.id) {
                    state.untap_at(slot);
                    TraceHit::record::<TRACE>(trace, source.card, source.controller,
                        HookKind::KillTrigger { source_id: source.id, victim_id });
                }
            }
            WaveStep::Fire(DeathTrigger::Artifact(effect)) => {
                effect.resolve::<TRACE>(state, trace);
            }
            WaveStep::Fire(DeathTrigger::Site(effect)) if effect.geistwood_victim.is_none() => {
                effect.resolve::<TRACE, R>(state, registry, trace);
            }
            WaveStep::Fire(DeathTrigger::Site(effect)) => {
                flow.checkpoint(state);
                flow.begin_local_callback(state);
                effect.resolve::<TRACE, R>(state, registry, trace);
                flow.end_local_callback(state);
                if state.phase == Phase::Over { continue; }
                if let Some(window) = Window::pending(state) {
                    flow.suspend_interrupt(state, window);
                    return;
                }
                let (_, nested) = mark_wave::<TRACE, R>(state, registry, trace, None);
                if let Some(nested) = nested { flow.push(state, nested); }
            }
            WaveStep::Fire(trigger @ (DeathTrigger::Deathrite(unit) | DeathTrigger::EscrowedDeathrite { unit } | DeathTrigger::RedirectDraw(unit))) => {
                if matches!(trigger, DeathTrigger::EscrowedDeathrite { .. }) || state.unit_index(unit.id).is_some() {
                    flow.checkpoint(state);
                    flow.begin_local_callback(state);
                    if matches!(trigger, DeathTrigger::RedirectDraw(_)) {
                        if TRACE {
                            trace.push(TraceHit { card: unit.card, controller: unit.controller, hook_kind: HookKind::Deathrite });
                        }
                        crate::resolution::declared_draw::start(
                            state, unit.controller, unit.card, 1,
                            crate::resolution::declared_draw::Completion::Resume,
                        );
                    } else {
                        fire_deathrite::<TRACE, R>(state, unit, registry, trace);
                    }
                    flow.end_local_callback(state);
                    if state.phase == Phase::Over { continue; }
                    if let Some(window) = Window::pending(state) {
                        flow.suspend_interrupt(state, window);
                        return;
                    }
                    let (_, nested) = mark_wave::<TRACE, R>(state, registry, trace, None);
                    if let Some(nested) = nested { flow.push(state, nested); }
                }
            }
            WaveStep::Drained => {
                if flow.is_empty() { cleanup(state); }
            }
        }
    }
}

fn cleanup(state: &mut GameState) {
    settle_marked_deaths(state).expect("death cleanup must preserve world invariants");
    state.cremating = false;
    crate::catalog::sites_auras::midsummer_sba(state);
    state.refresh_ongoing_effects();
}

fn banish_copies(state: &mut GameState, card: CardId, owner: PlayerId, searcher: PlayerId, search_owner:bool) {
    let copies: smallvec::SmallVec<[u16; 4]> = state.units.iter()
        .filter(|unit| !unit.is_avatar && unit.card == card)
        .map(|unit| unit.id).collect();
    for id in copies {
        crate::effects::banish_minion(state, id, false);
    }
    if search_owner {crate::search::banish_named(state, searcher, owner, card, true);}
}

/// What the current board does to one unit.
struct Fate {
    unit: Unit,
    spends_ward: bool,
    /// Gilded Aegises used up, oldest first.
    aegises: SmallVec<[u16; 1]>,
    outcome: Outcome,
}

enum Outcome {
    Stays,
    /// It cannot exist in the void.
    Lost,
    /// Returned to hand instead of dying.
    Rescued,
    SpendsLife { retry: bool },
    Dies,
}

/// Decide a unit's fate without changing the board.
fn judge(state: &GameState, index: usize, terrain: TerrainMasks) -> Option<Fate> {
    let unit = state.units[index];
    if unit.is_avatar || unit.marked_for_death {
        return None;
    }
    let mut fate = Fate { unit, spends_ward: false, aegises: SmallVec::new(), outcome: Outcome::Stays };
    let bad_region = cannot_survive(state, &unit, terrain)
        || crate::catalog::sites_auras::sea_of_ash_kills(state, &unit)
        || crate::catalog::minion_conditions::castle_haunt_left_site(state, &unit);
    if unit.region == Region::Void && bad_region {
        fate.outcome = Outcome::Lost;
        return Some(fate);
    }
    if unit.defer_death_retry {
        return None;
    }
    let sacrificed = unit.death_request == Some(crate::state::DeathRequest::Sacrifice);
    let mut destroyed = unit.death_request.is_some();
    // The Doom of Dilmun FAQ protects against death by lethal damage and terrain as well.
    if !sacrificed
        && (crate::catalog::minion_restrictions::cannot_be_destroyed(state, &unit)
            || crate::catalog::minion_entry::cannot_die(state, &unit)
            || crate::catalog::special_actions::cannot_die(state, &unit))
    {
        return Some(fate);
    }
    if destroyed && !sacrificed && unit.ward && !unit.is_disabled() {
        fate.spends_ward = true;
        destroyed = false;
    }
    let defence = state.unit_defence(&unit);
    if !destroyed && !bad_region && (unit.damage <= 0 || unit.damage < defence) {
        return Some(fate);
    }
    if sacrificed {
        fate.outcome = Outcome::Dies;
        return Some(fate);
    }
    // An Aegis replaces one death. Nothing it does helps a minion that cannot
    // live here or has no power, so that one goes on to die again.
    let doomed = bad_region || defence == 0;
    let mut aegises: SmallVec<[u16; 1]> = state
        .artifacts
        .iter()
        .filter(|artifact| {
            artifact.carried_by == Some(unit.id)
                && matches!(artifact.card.mortality(), Some(crate::generated_rule_permissions::Mortality::HealBearerAndBanishSelf { .. }))
                && !state.artifact_silenced_by_acid_rain(artifact)
        })
        .map(|artifact| artifact.id)
        .collect();
    aegises.sort_unstable();
    if !doomed {
        aegises.truncate(1);
    }
    fate.aegises = aegises;
    fate.outcome = if !doomed && !fate.aegises.is_empty() {
        Outcome::Stays
    } else if crate::catalog::minion_flights::iseult_saves(state, &unit) {
        Outcome::Rescued
    } else if unit.lives_spent() < unit.card.death_preventions() && !unit.silenced && !unit.is_disabled() {
        Outcome::SpendsLife { retry: doomed }
    } else {
        Outcome::Dies
    };
    Some(fate)
}

fn mark_wave<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
    credit: Option<&crate::catalog::warp::StrikeCredit>,
) -> (bool, Option<DeathWave>) {
    crate::sites::play::settle_stranded_edges::<TRACE>(state, trace);
    let killers = std::mem::take(&mut state.kill_credit);
    let terrain = state.terrain_masks();
    for unit in &mut state.units {
        unit.region = subsurface_for_terrain(unit.region, unit.sq, terrain);
        unit.burrowed_safely &= unit.region == Region::Underground;
    }
    for artifact in &mut state.artifacts {
        artifact.region = subsurface_for_terrain(artifact.region, artifact.sq, terrain);
    }
    crate::ecs::animation::sync(state);
    state.refresh_ongoing_effects();
    crate::catalog::sites_auras::midsummer_sba(state);
    let previous_count = state.units.len();
    crate::ecs::geometry::settle_void_occupants(state);
    let mut changed = state.units.len() != previous_count;
    if changed {
        state.refresh_ongoing_effects();
    }

    let mut dropped = false;
    for index in 0..state.units.len() {
        let unit = state.units[index];
        let Some(id) = unit.carried_by else { continue };
        let retains_transport = state.unit_index(id).is_some_and(|slot| {
            let carrier = &state.units[slot];
            crate::ecs::attachment::UnitTransport::of(state, carrier)
                // Being weaker only matters at the pickup (FAQ, Bodach Bogeyman).
                .is_some_and(|rule| rule.allows(state, carrier, &unit))
                && !crate::catalog::minion_drags::monument_form(state, &unit)
                && crate::ecs::geometry::units_share_location(state, &unit, carrier)
        });
        if !retains_transport {
            state.units[index].carried_by = None;
            dropped = true;
        }
    }
    if dropped {
        // Some units are only disabled while they are carried.
        state.refresh_ongoing_effects();
    }

    // Everyone is judged on the board as it stands. Only then does anyone leave,
    // so a dying minion can still save another in the same wave.
    let mut order: SmallVec<[usize; 16]> = (0..state.units.len()).collect();
    order.sort_unstable_by_key(|&index| state.units[index].id);
    let fates: SmallVec<[Fate; 8]> = order.into_iter().filter_map(|index| judge(state, index, terrain)).collect();

    let mut newly_marked = StackVec::<Unit, 40>::new();
    let mut lost = SmallVec::<[u16; 4]>::new();
    let mut rescued = SmallVec::<[u16; 4]>::new();
    for fate in &fates {
        let index = state.unit_index(fate.unit.id).expect("judged unit");
        state.units[index].death_request = None;
        state.units[index].ward &= !fate.spends_ward;
        changed |= !fate.aegises.is_empty() || !matches!(fate.outcome, Outcome::Stays);
        for &id in &fate.aegises {
            let slot = state.artifacts.iter().position(|artifact| artifact.id == id).expect("judged Aegis");
            let aegis = state.artifacts[slot];
            state.units[index].damage = 0;
            if TRACE {
                trace.push(TraceHit {
                    card: aegis.card,
                    controller: state.artifact_controller(&aegis).unwrap_or(fate.unit.controller),
                    hook_kind: HookKind::DeathPrevented,
                });
            }
            crate::ecs::lifecycle::remove_artifact_at(
                state,
                slot,
                crate::ecs::lifecycle::ArtifactDestination::Banished,
                crate::ecs::lifecycle::ArtifactOrder::KeepOrder,
            )
            .expect("banishing Gilded Aegis preserves artifact custody");
        }
        match fate.outcome {
            Outcome::Stays => {}
            Outcome::Lost => lost.push(fate.unit.id),
            Outcome::Rescued => rescued.push(fate.unit.id),
            Outcome::SpendsLife { retry } => {
                let survivor = &mut state.units[index];
                survivor.lives_spent += 1;
                survivor.damage = 0;
                // Kurio settles the other Deathrites and cemetery moves before
                // attempting another death from the same inhospitable location.
                survivor.defer_death_retry = retry;
                if TRACE {
                    trace.push(TraceHit {
                        card: fate.unit.card,
                        controller: fate.unit.controller,
                        hook_kind: HookKind::DeathPrevented,
                    });
                }
            }
            Outcome::Dies => {
                state.units[index].marked_for_death = true;
                newly_marked.push(fate.unit);
            }
        }
    }
    extract_units_together(state, &lost, UnitDestination::Banished)
        .expect("void banishment must preserve world invariants");
    if extract_units_together(state, &rescued, UnitDestination::Hand).is_err() {
        for id in rescued {
            let index = state.unit_index(id).expect("unit that could not be returned");
            state.units[index].marked_for_death = true;
            newly_marked.push(state.units[index]);
        }
    }

    // Capture replacements before removing anyone. A simultaneous victim may
    // itself be the source, and an in-play copy may already be in this wave.
    let mut replacements = smallvec::SmallVec::<[(CardId, PlayerId, PlayerId,bool); 2]>::new();
    for unit in &newly_marked {
        let sources = credit.filter(|hit| hit.damaged.contains(&unit.id))
            .map(|hit| hit.attacker).into_iter().chain(killers.killers(unit.id));
        if let Some((searcher,search_owner)) = sources.filter_map(|id|state.unit_index(id)).map(|i|&state.units[i])
            .filter(|source| !source.silenced && !source.is_disabled())
            .find_map(|source| crate::abilities_layer::cards(state,source).iter().find_map(|c|match c.mortality()? {
                crate::generated_rule_permissions::Mortality::BanishKilledMinionAndCopies {search_owner}=>Some((source.controller,search_owner)),
                _=>None,
            }))
            && !crate::catalog::minion_restrictions::cannot_be_banished(state, unit)
            && !replacements.contains(&(unit.card,unit.owner,searcher,search_owner))
        {
            replacements.push((unit.card,unit.owner,searcher,search_owner));
        }
    }
    if !replacements.is_empty() {
        for (card, owner, searcher,search_owner) in replacements {
            banish_copies(state, card, owner, searcher,search_owner);
        }
        for i in (0..newly_marked.len()).rev() {
            if state.unit_index(newly_marked[i].id).is_none() {
                newly_marked.remove(i);
            }
        }
    }
    if newly_marked.is_empty() { return (changed, None); }
    for &unit in &newly_marked {
        if unit.region == Region::Underwater
            && terrain.water & crate::ecs::geometry::occupied_squares(&unit) != 0
            && !state.unit_keywords(&unit).has(Keywords::SUBMERGE)
        {
            crate::catalog::site_triggers::on_minion_drowned(state, unit.controller, unit.sq);
        }
    }
    let mut wave = DeathWave::new();
    for &unit in &newly_marked {
        if !unit.is_avatar {
            crate::catalog::minion_restrictions::on_minion_died(state, &unit);
        }
        let sources = credit
            .filter(|strike| strike.damaged.contains(&unit.id))
            .map(|strike| strike.attacker)
            .into_iter()
            .chain(killers.killers(unit.id));
        // Units that share the credit for a kill each count as having made it.
        let mut credited = smallvec::SmallVec::<[u16; 4]>::new();
        for source in sources {
            if !credited.contains(&source) {
                credited.push(source);
            }
            if let Some(index) = state.unit_index(source) {
                let killer = &mut state.units[index];
                killer.killed_minion = true;
                killer.killed_for_this_turn |= 1 << unit.controller;
            }
        }
        crate::catalog::minion_conditions::on_unit_died(state, &unit, &credited);
        crate::catalog::minion_drags::on_unit_died(state, &unit, &credited);
        let striker = credit.filter(|strike| strike.damaged.contains(&unit.id)).map(|strike| strike.attacker);
        for &killer in &credited {
            crate::catalog::minion_entry::on_unit_died(state, &unit, Some(killer), striker == Some(killer));
        }
        if !unit.silenced && !unit.is_disabled()
            && killers.has_redirect_death_draw(unit.id)
        {
            wave.orders[unit.controller as usize].push(DeathTrigger::RedirectDraw(unit));
        } else {
            for card in crate::abilities_layer::active_cards(state, &unit) {
                // A silenced bearer can still have an external Deathrite.
                let ability = Unit { card, silenced: false, ..unit };
                if has_deathrite(state, ability, registry) {
                    wave.orders[unit.controller as usize].push(DeathTrigger::Deathrite(ability));
                }
            }
        }
        wave.capture_passive(state, unit);
        if let Some(strike) = credit.filter(|strike| strike.damaged.contains(&unit.id)) {
            if let Some(source) = state.unit_index(strike.attacker).map(|slot| state.units[slot])
            {
                let enemy = source.controller != unit.controller;
                if enemy {
                    for card in crate::abilities_layer::trigger_sources(state, &source) {
                        if let Some(crate::generated_rule_permissions::PlunderRule::OnEnemyAttackKill { spells }) = card.plunder_rule() {
                            wave.orders[usize::from(source.controller)].push(DeathTrigger::Raid {
                                source: Unit { card, ..source }, victim_id: unit.id, defender: unit.controller, spells,
                            });
                        }
                    }
                }
                if enemy && let Some((card, count, optional)) = crate::catalog::artifacts_avatars::attack_draw(state, &source) {
                    wave.orders[usize::from(source.controller)].push(DeathTrigger::AttackDraw {
                        source: Unit { card, ..source }, victim_id: unit.id, count, optional,
                    });
                }
                if crate::catalog::artifacts_avatars::untap_on_kill(state, &source, enemy) {
                    wave.orders[usize::from(source.controller)].push(DeathTrigger::UntapAttacker {
                        source, victim_id: unit.id,
                    });
                }
            }
            for &effect in state.warps.iter().filter(|effect| {
                effect.unit_id == strike.attacker
                    && effect.card.kill_trigger_policy()
                        == Some(crate::catalog::warp::KillTriggerPolicy::UntapAttacker)
            }) {
                wave.orders[effect.controller as usize].push(DeathTrigger::Kill { effect, victim_id: unit.id });
            }
        }
    }
    // A dying Hillock Basilisk disables no one, and Deathrites must see that.
    if newly_marked.iter().any(|unit| crate::resting::watches_rest(state, unit)) {
        state.refresh_ongoing_effects();
    }
    (changed, wave.pending())
}

pub(crate) fn has_deathrite<R: ScriptRegistry>(state: &GameState, unit: Unit, registry: &R) -> bool {
    !unit.is_animist_spirit() && !unit.silenced && !unit.is_disabled()
        && (registry.native_deathrite(unit.card).is_some()
            || registry.deathrite(unit.card).is_some()
            || unit.card.archive_cycle().is_some()
            || !CARD_IR[unit.card.0 as usize].deathrite.is_empty()
            || crate::random::has_deathrite(unit.card)
            || crate::catalog::minion_triggers::has_deathrite(unit.card)
            || crate::catalog::permanent_actions::has_deathrite(unit.card)
            || crate::catalog::minion_drags::has_deathrite(state, &unit)
            || matches!(unit.card.mortality(),Some(crate::generated_rule_permissions::Mortality::LifeLossPerNearbySite{..})))
}

fn cannot_survive(state: &GameState, unit: &Unit, terrain: TerrainMasks) -> bool {
    let square = bit(unit.sq);
    match unit.region {
        Region::Surface => terrain.void & square != 0 && !state.unit_keywords(unit).has(Keywords::VOIDWALK),
        Region::Void => terrain.void & square == 0 || !state.unit_keywords(unit).has(Keywords::VOIDWALK),
        Region::Underground | Region::Underwater => {
            if terrain.locations(unit.region) & square == 0 {
                return true;
            }
            // Each subsurface portion follows the terrain above it, even when
            // a change at a different portion leaves the anchor untouched.
            let occupied = crate::ecs::geometry::occupied_squares(unit);
            let keywords = state.unit_keywords(unit);
            (terrain.land & occupied != 0 && !keywords.has(Keywords::BURROWING))
                || (terrain.water & occupied != 0 && !keywords.has(Keywords::SUBMERGE))
        }
    }
}

fn subsurface_for_terrain(region: Region, sq: u8, terrain: TerrainMasks) -> Region {
    match region {
        Region::Underground if terrain.water & bit(sq) != 0 => Region::Underwater,
        Region::Underwater if terrain.land & bit(sq) != 0 => Region::Underground,
        _ => region,
    }
}
