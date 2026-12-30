//! Area-of-effect cards and the rule flags closed alongside them.
//!
//! Damage grids exist only in card art. Each grid is declared in the catalogue as the figure printed on the
//! card (top row first, blanks as 0) and every card applies it through `grid_hits`, the one routine
//! that turns "a pattern of damage around a square" into simultaneous damage to the units the
//! card reaches. The rulebook lets a grid be rotated and reflected, so a card that asks for a
//! direction takes any of the four and the printed top points that way.

use crate::cards::CardId;
use crate::casting::costs::{CostSubject, CostRule, Fate, Offering, Pay, Zone};
use crate::catalog::damage_allocation::{Reach, allocate, begin, directed, grid_hits};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::credit::Cause;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TargetSpec, TraceHit};
use crate::engine::{Action, PromptReply, check_state_based_with};
use crate::grid::{CardinalDirection, adjacent_mask, bit};
use crate::state::{GameState, Phase, PlayerId, Unit};
use smallvec::SmallVec;

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// Interrogator draws owed for strikes outside a fight, by drawing player.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "SmallVec::is_empty"))]
    owed: SmallVec<[(PlayerId,i16); 2]>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    after: Option<Box<AfterStrike>>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        owed: SmallVec::new_const(),
        after: None,
    };
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum AfterStrike {
    Fight(Box<crate::combat::Battle>),
    Damage(crate::damage::scripted::Return, Vec<crate::catalog::rack::Stretch>),
    Ranged(crate::combat::projectile::Projectile, Vec<crate::catalog::rack::Stretch>),
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none() && self.owed.is_empty() && self.after.is_none()
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Prompt {
    /// Interrogator: the struck player pays 3 life or the Interrogator's controller draws.
    Interrogate { payer: PlayerId, life:i16 },
}

impl AccessPayload for Prompt {
    fn player(self) -> PlayerId {
        match self {
            Self::Interrogate { payer, .. } => payer,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if player != self.player() {
            return;
        }
        let Self::Interrogate { payer, life } = self;
        if crate::catalog::collection_access::can_pay_interrogator(state, payer, life) {
            offer(Action::ChoosePayment { pay: true });
        }
        offer(Action::ChoosePayment { pay: false });
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    state.area_effects.prompt = None;
    state.area_effects.owed.clear();
    if let Some(after) = state.area_effects.after.take() {
        after.cancel(state);
    }
}

impl AfterStrike {
    pub(crate) fn cancel(self, state: &mut GameState) {
        if let Self::Damage(tail, _) = self {
            tail.cancel(state);
        }
    }

    pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        if !matches!(self, Self::Fight(_)) && interrupt::<TRACE>(state, trace) {
            suspend(state, self);
        } else {
            self.finish::<TRACE, R>(state, registry, trace);
        }
    }

    fn finish<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        match self {
            Self::Fight(battle) => battle.after_splash::<TRACE, R>(state, registry, trace),
            Self::Damage(tail, stretches) => tail.finish::<TRACE, R>(state, stretches, registry, trace),
            Self::Ranged(projectile, stretches) => {
                assert!(state.projectile.is_none());
                state.projectile = Some(projectile);
                crate::combat::projectile::finish_impact::<TRACE, R>(state, stretches, registry, trace);
                crate::combat::projectile::resume::<TRACE, R>(state, registry, trace);
            }
        }
    }
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let payload = AccessPrompt::take_reply(
        &mut state.area_effects.prompt, player, action,
        "no Interrogator choice pending", "invalid Interrogator choice",
    )?;
    let (Prompt::Interrogate { payer, life }, Action::ChoosePayment { pay }) = (payload, action) else {
        unreachable!("validated Interrogator choice");
    };
    crate::catalog::collection_access::resolve_interrogation::<TRACE>(state, payer, life, pay, trace);
    if interrupt::<TRACE>(state, trace) {
        return Ok(());
    }
    if let Some(after) = state.area_effects.after.take() {
        after.finish::<TRACE, R>(state, registry, trace);
    } else {
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Interrogator outside a fight
// ---------------------------------------------------------------------------

/// A strike outside a fight (Smite, Leap Attack, Falling Star, a shot): when an ally of an active
/// Interrogator struck an enemy Avatar, its controller is owed a draw unless the Avatar's
/// controller pays. Fights queue the same choice on their own strike pass.
pub(crate) fn note_strike(state: &mut GameState, striker: u16, struck: u16) {
    if let Some(drawer) = crate::catalog::collection_access::interrogator_drawer(state, striker, struck) {
        state.area_effects.owed.push(drawer);
    }
}

/// Drain mandatory draws and stop before settlement if the payer can choose.
pub(crate) fn interrupt<const TRACE: bool>(state: &mut GameState, trace: &mut Vec<TraceHit>) -> bool {
    while !state.area_effects.owed.is_empty() && state.phase != Phase::Over {
        let (drawer,life) = state.area_effects.owed.remove(0);
        let payer=1-drawer;
        if crate::catalog::collection_access::can_pay_interrogator(state, payer, life) {
            let prompt = Prompt::Interrogate { payer, life };
            state.area_effects.prompt = Some(AccessPrompt::new(state, prompt));
            return true;
        } else {
            crate::catalog::collection_access::resolve_interrogation::<TRACE>(state, payer, life, false, trace);
        }
    }
    false
}

pub(crate) fn suspend(state: &mut GameState, after: AfterStrike) {
    assert!(state.area_effects.prompt.is_some() && state.area_effects.after.is_none());
    state.area_effects.after = Some(Box::new(after));
}

/// Direct engine strikes may have no scripted return slot.
pub(crate) fn after_action<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if !state.area_effects.owed.is_empty() && state.death_flow.is_none()
        && !state.has_pending_response() && crate::ecs::interrupt::Window::pending(state).is_none()
    {
        interrupt::<TRACE>(state, trace);
    }
}

// ---------------------------------------------------------------------------
// Grids
// ---------------------------------------------------------------------------

pub(crate) use crate::generated_rule_permissions::Grid;
use crate::generated_rule_permissions::Burst;
impl Grid {
    /// The squares the grid covers around `origin` with its printed top pointing `facing`,
    /// each with its damage. Squares outside the realm drop out.
    pub(crate) fn around(&self, origin: u8, facing: CardinalDirection) -> Vec<(u8, i16)> {
        directed(origin, facing, self.0)
    }
}

fn other_units(state: &GameState, ctx: EffectCtx, cells: &[(u8, i16)]) -> Vec<(u16, i16)> {
    grid_hits(state, ctx, cells, Reach::SameRegion, |unit| Some(unit.id) != ctx.source_unit)
}

// ---------------------------------------------------------------------------
// Craterize and Meteor Shower: costs and targets declared as the spell is cast
// ---------------------------------------------------------------------------

/// Sites to target with Meteor Shower: in the caster's region, and sharing no border with a site
/// already chosen. Only squares from which the remaining targets can still be found are offered.
/// The Orb uses the same region, border and completion constraints as the cast.
pub(crate) fn ordered_sites(state: &GameState, caster: &Unit, chosen: &[u16], count:u8) -> SmallVec<[u16; 8]> {
    let mut out = SmallVec::new();
    let mut pool = 0u32;
    crate::actions::magic_locations_at_origin(state, caster, TargetSpec::Site, |sq, _| {
        if let Some(sq) = sq {
            pool |= bit(sq);
        }
    });
    let wrap = state.edges_connected();
    let picked = chosen.iter().fold(0u32, |mask, &sq| mask | bit(sq as u8));
    let blocked = chosen.iter().fold(picked, |mask, &sq| mask | adjacent_mask(sq as u8, wrap));
    let need = usize::from(count).saturating_sub(chosen.len() + 1);
    for sq in crate::ecs::geometry::squares(pool & !blocked) {
        let after = blocked | bit(sq) | adjacent_mask(sq, wrap);
        if completes(pool & !after, wrap, need) {
            out.push(u16::from(sq));
        }
    }
    out
}

/// Whether `need` more squares of `pool` can be picked with no two sharing a border.
fn completes(pool: u32, wrap: bool, need: usize) -> bool {
    if need == 0 {
        return true;
    }
    crate::ecs::geometry::squares(pool).any(|sq| completes(pool & !(bit(sq) | adjacent_mask(sq, wrap)), wrap, need - 1))
}

static CRATERIZE_COST: CostRule = CostRule {
    required: &[Pay::Offer(Offering {
        zones: &[Zone::Hand],
        fate: Fate::Discard,
        subject: CostSubject::Site,
        reduces: 0,
        max: 1,
    })],
    optional: &[],
    discard_random_for_mana: false,
    extra_targets: None,
};

pub(crate) fn rule(card:CardId)->Option<&'static CostRule> {
    (matches!(card.burst(),Some(Burst::DiscardSiteForBlast{..}))).then_some(&CRATERIZE_COST)
}
pub(crate) fn has_ordered_sites(card: CardId) -> bool {
    crate::casting::costs::extra(card).is_some_and(|extra|extra.domain==crate::casting::costs::ExtraDomain::OrderedSites)
}

/// Every site in the caster's region is a legal target, whoever stands on it.
pub(crate) fn magic_choices(state: &GameState, caster: &Unit, add: impl FnMut(Option<u8>, Option<u16>)) {
    crate::actions::magic_locations_at_origin(state, caster, TargetSpec::Site, add);
}

pub(crate) fn craterize<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(Burst::DiscardSiteForBlast{grid,destroy})=ctx.source_card.burst() else {return false};
    begin::<TRACE>(state, ctx, owner, copied, trace);
    let mut hits = Vec::new();
    if let Some(sq) = ctx.target_sq.filter(|&sq| state.sites[usize::from(sq)].is_some()) {
        if destroy {crate::effects::destroy_site::<TRACE>(state, sq, ctx.controller, trace);}
        let cells = grid.around(sq, CardinalDirection::North);
        hits = grid_hits(state, EffectCtx { sq, ..ctx }, &cells, Reach::AboveOrBelow, |_| true);
    }
    allocate::<TRACE, R>(state, ctx, hits, Vec::new(), registry, trace);
    true
}

pub(crate) fn damage_ordered_sites<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
    grids:&[Grid],
) -> bool {
    begin::<TRACE>(state, ctx, owner, copied, trace);
    let sites = crate::casting::costs::take_targets(state, ctx.controller, ctx.source_card);
    let mut cells = Vec::new();
    for (sq,area) in sites.into_iter().map(|sq|sq as u8).zip(grids) {
        if state.sites[usize::from(sq)].is_none() || crate::catalog::targeted_magic::site_ward_blocks(state, ctx.controller, sq) {
            continue;
        }
        cells.extend(area.around(sq, CardinalDirection::North));
    }
    let hits = grid_hits(state, ctx, &cells, Reach::Atop, |_| true);
    allocate::<TRACE, R>(state, ctx, hits, Vec::new(), registry, trace);
    true
}

// ---------------------------------------------------------------------------
// King Krakalak and Hellstar
// ---------------------------------------------------------------------------

/// Genesis abilities owned by this module. Returns true when the card is handled here.
pub(crate) fn genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(Burst::SacrificeSiteOnEntry{grid})=ctx.source_card.burst() else {
        return false;
    };
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::Genesis);
    // Only a site its controller can sacrifice pays the cost. It leaves Rubble behind, and the
    // card waits until the damage has been dealt before it reaches the cemetery.
    let own_site = state.sites[usize::from(ctx.sq)].is_some_and(|site| !site.is_rubble && site.controller == ctx.controller);
    if !own_site {
        return true;
    }
    let cremated = crate::catalog::site_triggers::banish_instead_of_cemetery(state);
    let Some((mut site, owner)) = crate::effects::take_site_as_rubble::<TRACE>(state, ctx.sq, ctx.controller, true, trace)
    else {
        return true;
    };
    if cremated && !crate::catalog::site_triggers::banish_instead_of_cemetery(state) {
        // Kor Crematory banishes itself, so nothing is left to reach the cemetery.
        state.players[usize::from(owner)].banished.push(site);
        site = crate::generated_rule_permissions::RUBBLE_SITE;
    }
    state.kill_credit.record(Cause::Ability, ctx.source_unit, None);
    let cells = grid.around(ctx.sq, CardinalDirection::North);
    let hits = other_units(state, *ctx, &cells);
    let after = crate::damage::scripted::Return::Sacrifice { site, owner, entry: None };
    crate::damage::scripted::start_effect::<TRACE, R>(state, *ctx, hits, after, registry, trace);
    true
}

/// Hellstar's start-of-turn burst: each other unit at the affected locations takes damage.
pub(crate) fn hellstar_start<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: &EffectCtx, registry: &R, trace: &mut Vec<TraceHit>,
) {
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::StartOfTurn);
    state.kill_credit.record(Cause::Ability, ctx.source_unit, None);
    let Some(Burst::StartDamageOthers{grid})=ctx.source_card.burst() else {return};
    let cells = grid.around(ctx.sq, CardinalDirection::North);
    let hits = other_units(state, *ctx, &cells);
    crate::damage::scripted::start_effect::<TRACE, R>(
        state, *ctx, hits, crate::damage::scripted::Return::Caller, registry, trace,
    );
}

// ---------------------------------------------------------------------------
// Directional area damage after payment
// ---------------------------------------------------------------------------

pub(crate) fn lethal_area<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    index: usize,
    facing: CardinalDirection,
    grid: Grid,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let source = state.units[index];
    let source_id = source.id;
    state.kill_credit.record(Cause::Ability, Some(source_id), None);
    let ctx = EffectCtx {
        source_card: source.card,
        source_unit: Some(source_id),
        controller: player,
        sq: source.sq,
        region: source.region,
        target_unit: None,
        target_sq: None,
    };
    let cells = grid.around(source.sq, facing);
    let hits = other_units(state, ctx, &cells);
    crate::damage::scripted::start_lethal::<TRACE, R>(state, ctx, hits, registry, trace);
}
