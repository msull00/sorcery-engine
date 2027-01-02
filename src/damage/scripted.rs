//! Damage and strike continuations for effects outside combat and flight.

use crate::cards::{CardId, CardType};
use crate::damage::prevention::{DamageAmount, DamageBatch, Impact};
use crate::damage::redirect::{self as damage_redirect, Hit, Redirect};
use crate::ecs::credit::Cause;
use crate::effects::{EffectCtx, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, PreparedStrike};
use crate::catalog::rack::AfterStrike;
use crate::state::{GameState, PlayerId};
use crate::unit_magic::FinalZone;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum Return {
    Spell(FinalZone),
    CastReaction,
    /// Trigger only on the original recipient after redirection and prevention.
    HealOnDamage { player: PlayerId, target: u16, minimum: i16, heal: i16 },
    /// The next instruction heals regardless of which unit took damage.
    Heal { player: PlayerId, amount: i16 },
    UntapOnDamage { target: u16, minimum: i16 },
    SummonPerFatalHit { player: PlayerId, token: CardId, at: crate::grid::Loc },
    Settlement,
    /// Damage redirected from an already resolved site strike. No new strike
    /// occurs, but it retains strike prevention and any original attack credit.
    SiteStrike { attacker: Option<u16> },
    SiteActivation { card: CardId, owner: PlayerId },
    Sacrifice {
        site: CardId,
        owner: PlayerId,
        entry: Option<Box<(crate::summon::EntryBatch, Option<crate::summon::Arrival>)>>,
    },
    /// The suspended caller owns custody and state-based settlement.
    Caller,
    /// A suspended sequence owns its own final zone. A standalone group
    /// owns the spell until damage, interruptions and deaths have settled.
    StrikeGroup {
        strikes: Vec<PreparedStrike>,
        spell: Option<FinalZone>,
        /// Standalone abilities have no suspended spell sequence to settle deaths.
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
        standalone: bool,
    },
    Allocation { controller: PlayerId, disable: Vec<u16> },
    /// Disable the original group after its damage has landed, before checking deaths.
    Disable { controller: PlayerId, units: Vec<u16> },
    /// Pull the original target, even if the damage went elsewhere.
    #[cfg_attr(feature = "serde", serde(rename = "PullAndDraw"))]
    Pull(EffectCtx),
    /// The last reveal completed. Resume any remaining draws after damage.
    Draw(Box<crate::resolution::draw::DrawFlow>),
    Splash(Box<super::splash::Sequence>),
    EndTurnDamage(u16),
    Movement(Box<crate::movement::spell::AfterFire>),
    SiteGenesis(Box<crate::ecs::site_genesis::SiteGenesis>),
    Sentinel(u16),
    AuraExpiry { aura: u16, strikes: Vec<PreparedStrike> },
    RiteOfEruption { aura_id: u16, sq: u8, controller: PlayerId },
}

impl Return {
    pub(crate) fn cancel(self, state: &mut GameState) {
        match self {
            Self::SiteActivation { card, owner } => state.put_in_cemetery(owner, card),
            Self::Sacrifice { site, owner, entry } => {
                state.put_in_cemetery(owner, site);
                if let Some(entry) = entry {
                    entry.0.finish_canceled(state);
                }
            }
            Self::Spell(zone) | Self::StrikeGroup { spell: Some(zone), .. } => zone.transfer(state),
            Self::Allocation { .. } => crate::catalog::damage_allocation::cancel(state),
            Self::Movement(after) => after.finish_spell(state),
            Self::Draw(draw) => crate::resolution::draw::cancel_flow(state, *draw),
            Self::Splash(next) => next.cancel(state),
            Self::CastReaction
            | Self::Pull(_)
            | Self::HealOnDamage { .. }
            | Self::UntapOnDamage { .. }
            | Self::SummonPerFatalHit { .. }
            | Self::Disable { .. }
            | Self::Heal { .. }
            | Self::Caller
            | Self::StrikeGroup { spell: None, .. }
            | Self::Settlement
            | Self::SiteStrike { .. }
            | Self::EndTurnDamage(_)
            | Self::SiteGenesis(_)
            | Self::Sentinel(_)
            | Self::AuraExpiry { .. }
            | Self::RiteOfEruption { .. } => {}
        }
    }

    fn on_damage(&self, state: &mut GameState, source: CardId, recipient: u16, amount: i16) {
        if let Self::UntapOnDamage { target, minimum } = *self
            && recipient == target && amount >= minimum
        {
            crate::effects::untap_unit(state, recipient);
        }
        if let Self::HealOnDamage { player, target, minimum, heal } = *self
            && recipient == target
            && amount >= minimum
            && (source.def().card_type != CardType::Site || !state.avatar_protected_from_site(player))
        {
            crate::effects::gain_avatar_life(state, player, heal);
        }
    }

    pub(crate) fn finish<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        stretches: Vec<crate::catalog::rack::Stretch>,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if let Self::SiteActivation { card, owner } = self {
            crate::sites::activation::finish_sacrifice::<TRACE, R>(state, card, owner, registry, trace);
            return;
        }
        if let Self::Sacrifice { site, owner, entry } = self {
            state.put_in_cemetery(owner, site);
            if let Some(entry) = entry {
                let (batch, arrival) = *entry;
                batch.after_genesis::<TRACE, R>(arrival, state, registry, trace);
            }
            return;
        }
        if let Self::Heal { player, amount } = self {
            return crate::effects::gain_avatar_life(state, player, amount);
        }
        if let Self::Disable { controller, units } = self {
            return crate::effects::disable_until_next_turn(state, controller, &units);
        }
        if let Self::Allocation { controller, disable } = self {
            return crate::catalog::damage_allocation::after_damage::<TRACE, R>(
                state, controller, disable, registry, trace,
            );
        }
        if let Self::Splash(next) = self {
            return next.resume::<TRACE, R>(state, registry, trace);
        }
        if let Self::Draw(draw) = self {
            return crate::resolution::draw::after_damage::<TRACE, R>(state, *draw, registry, trace);
        }
        if let Self::Pull(ctx) = self {
            return crate::catalog::zone_choices::pull_after_damage::<TRACE, R>(
                state, ctx, registry, trace,
            );
        }
        if matches!(self, Self::Caller | Self::StrikeGroup { spell: None, standalone: false, .. }) && stretches.is_empty() {
            return;
        }
        if let Self::Movement(after) = self {
            after.settle_depth::<TRACE, R>(state, registry, trace);
            return;
        }
        if let Self::SiteGenesis(after) = self {
            after.after_damage::<TRACE, R>(state, registry, trace);
            return;
        }
        if let Self::RiteOfEruption { aura_id, sq, controller } = self {
            crate::turn::aura::destroy_rite_square::<TRACE, R>(
                state, aura_id, sq, controller, registry, trace,
            );
            return;
        }
        if let Self::AuraExpiry { aura, .. } = self {
            if stretches.is_empty() {
                crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
                if state.death_flow.is_some() {
                    crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::AuraExpiry(aura));
                } else {
                    crate::turn::aura::remove(state, aura);
                }
            } else {
                crate::catalog::rack::settle_then_start::<TRACE, R>(state, stretches, AfterStrike::AuraExpiry(aura), registry, trace);
            }
            return;
        }
        if stretches.is_empty() {
            if let Self::Sentinel(artifact) = self {
                crate::traps::damage::rotate_sentinel(state, artifact);
            }
            if let Self::EndTurnDamage(unit_id) = self
                && let Some(slot) = state.unit_index(unit_id)
            {
                state.units[slot].interact();
            }
            crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
            if let Self::Spell(zone) | Self::StrikeGroup { spell: Some(zone), .. } = self {
                zone.after_deaths(state);
            }
            return;
        }
        let after = match self {
            Self::Caller | Self::Settlement | Self::StrikeGroup { spell: None, .. } => AfterStrike::Sequence,
            Self::Spell(zone) | Self::StrikeGroup { spell: Some(zone), .. } => AfterStrike::Spell(zone),
            Self::CastReaction => AfterStrike::CastReaction,
            Self::HealOnDamage { .. }
            | Self::UntapOnDamage { .. }
            | Self::SummonPerFatalHit { .. }
            | Self::Disable { .. }
            | Self::Heal { .. }
            | Self::Sacrifice { .. }
            | Self::SiteActivation { .. }
            | Self::Allocation { .. }
            | Self::Draw(_)
            | Self::Splash(_)
            | Self::Pull(_)
            | Self::SiteStrike { .. }
            | Self::EndTurnDamage(_)
            | Self::Movement(_)
            | Self::SiteGenesis(_)
            | Self::Sentinel(_)
            | Self::AuraExpiry { .. }
            | Self::RiteOfEruption { .. } => {
                unreachable!("strike has no Rack caller")
            }
        };
        crate::catalog::rack::settle_then_start::<TRACE, R>(state, stretches, after, registry, trace);
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Source {
    card: CardId,
    strike: Option<PreparedStrike>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    lethal: bool,
    credit: Option<(Cause, u16)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    unit_source: Option<crate::damage::prevention::UnitSource>,
}

impl Source {
    pub(crate) fn uncredited(
        card: CardId, strike: Option<PreparedStrike>, unit_source: Option<crate::damage::prevention::UnitSource>,
    ) -> Self {
        Self { card, strike, lethal: false, credit: None, unit_source }
    }

    pub(crate) fn strike(&self) -> Option<&PreparedStrike> {
        self.strike.as_ref()
    }

    pub(crate) fn unit_source(&self) -> Option<crate::damage::prevention::UnitSource> {
        self.unit_source
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct ScriptedDamage {
    damage: DamageBatch<crate::state::PerUnit<Option<crate::damage::prevention::Impact>>>,
    card: Option<CardId>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    standalone: Vec<DamageAmount>,
    credit: Option<(Cause, u16)>,
    after: Return,
}

pub(crate) fn start_strike<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    source_id: u16,
    target_id: u16,
    after: Return,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(strike) = PreparedStrike::begin(state, source_id, target_id) else {
        after.finish::<TRACE, R>(state, Vec::new(), registry, trace);
        return;
    };
    let source = Source {
        card: strike.source(),
        strike: Some(strike),
        lethal: false,
        credit: None,
        unit_source: None,
    };
    start::<TRACE, R>(state, source, [strike.damage()], after, registry, trace);
}

pub(crate) fn start_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    site: crate::state::Site,
    region: crate::grid::Region,
    target: u16,
    amount: i16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let ctx = EffectCtx {
        source_card: site.card,
        source_unit: None,
        controller: site.controller,
        sq: site.sq,
        region,
        target_unit: None,
        target_sq: None,
    };
    // A detached callback without a retained death-wave owner cannot yield.
    if state.settling_deaths && state.death_flow.is_none() && !crate::resolution::death::executing_wave(state) {
        crate::effects::deal_damage_from_effect(state, &ctx, [(target, amount)]);
        return;
    }
    start_effect::<TRACE, R>(state, ctx, [(target, amount)], Return::Settlement, registry, trace);
}

/// A site, aura or artifact deals damage in its own right.
pub(crate) fn start_card<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    card: CardId,
    hits: impl IntoIterator<Item = (u16, i16)>,
    after: Return,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if let Some(pending) = card_damage(state, card, None, hits, |_| {}) {
        *pending = after;
    } else {
        after.finish::<TRACE, R>(state, Vec::new(), registry, trace);
    }
}

pub(crate) fn pending_barriers(
    state: &mut GameState,
    hits: smallvec::SmallVec<[Impact; 2]>,
    totals: &[DamageAmount],
) {
    state.scripted_damage = Some(Box::new(ScriptedDamage {
        damage: DamageBatch::pending_barriers(state.active_player, hits),
        card: None,
        standalone: totals.to_vec(),
        credit: None,
        after: Return::Caller,
    }));
}

/// Resolve a non-unit card's damage without recursing into its parent. A
/// suspended parent supplies its continuation only when a decision is needed.
pub(crate) fn card_damage(
    state: &mut GameState,
    card: CardId,
    bearer: Option<u16>,
    hits: impl IntoIterator<Item = (u16, i16)>,
    mut on_damage: impl FnMut(u16),
) -> Option<&mut Return> {
    // The weapon remains the damage source. Its bearer earns kill credit
    // for the final recipient without granting the weapon Lethal.
    let credit = bearer.map(|id| (Cause::Damage, id));
    let mut hits: smallvec::SmallVec<[_; 4]> = hits.into_iter()
        .map(|(id, amount)| Hit::direct(id, amount)).collect();
    hits.sort_by_key(|hit| hit.recipient);
    let damage = if damage_redirect::has_replacements(state) {
        let source = Source { credit, ..Source::uncredited(card, None, None) };
        let Some(resolved) = Redirect::card_hits(state, source, hits.into_vec()) else {
            return pending_return(state);
        };
        DamageBatch::build(state, card, resolved, None)
    } else {
        DamageBatch::build(state, card, hits, None)
    };
    let damage = damage.advance(state, card, credit, |_, id| on_damage(id))?;
    state.scripted_damage = Some(Box::new(ScriptedDamage {
        damage, card: Some(card), standalone: Vec::new(), credit, after: Return::Caller,
    }));
    pending_return(state)
}

pub(crate) fn start_effect<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    hits: impl IntoIterator<Item = (u16, i16)>,
    after: Return,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    start::<TRACE, R>(state, effect_source(state, ctx), hits, after, registry, trace);
}

/// Lethal belongs to the effect, even when the unit lacks the keyword.
pub(crate) fn start_lethal<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: EffectCtx, hits: impl IntoIterator<Item = (u16, i16)>,
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    let source = Source { lethal: true, ..effect_source(state, ctx) };
    start::<TRACE, R>(state, source, hits, Return::Settlement, registry, trace);
}

fn effect_source(state: &GameState, ctx: EffectCtx) -> Source {
    let cause = if ctx.source_card.def().card_type == CardType::Magic {
        Cause::Magic
    } else {
        Cause::Ability
    };
    Source {
        lethal: false,
        card: ctx.source_card,
        strike: None,
        credit: ctx.source_unit.map(|unit| (cause, unit)),
        unit_source: ctx.damage_unit_source(state),
    }
}

pub(crate) fn redirect_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    kind: crate::effects::SiteDamage,
    lethal: bool,
    hit: (u16, i16),
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    use crate::effects::SiteDamage;
    let mut source = Source { lethal, ..effect_source(state, ctx) };
    let after = if kind == SiteDamage::Effect {
        Return::Settlement
    } else {
        source.credit = ctx.source_unit.map(|id| (Cause::Damage, id));
        let attacker = ctx.source_unit.filter(|_| kind == SiteDamage::Attack);
        Return::SiteStrike { attacker }
    };
    start::<TRACE, R>(state, source, [hit], after, registry, trace);
}

pub(crate) fn start_group<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    strikes: Vec<PreparedStrike>,
    spell: Option<FinalZone>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    start_strike_batch::<TRACE, R>(state, strikes, spell, false, registry, trace);
}

pub(crate) fn start_ability_strikes<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, striker: u16, targets: &[u16], registry: &R, trace: &mut Vec<TraceHit>,
) {
    let strikes = crate::engine::strike_units_together(state, striker, targets);
    start_strike_batch::<TRACE, R>(state, strikes, None, true, registry, trace);
}

/// Sir Agravaine's follow-up: a full strike that doesn't cost the striker its Stealth.
pub(crate) fn start_strike_keeping_stealth<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, striker: u16, target: u16, registry: &R, trace: &mut Vec<TraceHit>,
) {
    let strikes = PreparedStrike::begin(state, striker, target)
        .map(PreparedStrike::keeping_stealth).into_iter().collect();
    start_strike_batch::<TRACE, R>(state, strikes, None, true, registry, trace);
}

fn start_strike_batch<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, strikes: Vec<PreparedStrike>, spell: Option<FinalZone>,
    standalone: bool, registry: &R, trace: &mut Vec<TraceHit>,
) {
    let Some(&first) = strikes.first() else {
        if standalone {
            Return::Settlement.finish::<TRACE, R>(state, Vec::new(), registry, trace);
        } else if let Some(zone) = spell {
            Return::Spell(zone).finish::<TRACE, R>(state, Vec::new(), registry, trace);
        }
        return;
    };
    let source = Source {
        card: first.source(),
        strike: Some(first),
        unit_source: None,
        credit: None,
        lethal: false,
    };
    let hits: smallvec::SmallVec<[_; 4]> = strikes.iter().copied().map(PreparedStrike::damage).collect();
    start::<TRACE, R>(state, source, hits, Return::StrikeGroup { strikes, spell, standalone }, registry, trace);
}

pub(crate) fn start_strikes<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    striker: u16,
    targets: smallvec::SmallVec<[u16; 4]>,
    aura: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut strikes: Vec<PreparedStrike> = targets
        .iter()
        .filter_map(|&target| PreparedStrike::prepare(state, striker, target))
        .collect();
    let Some(first) = strikes.first_mut() else {
        crate::turn::aura::remove(state, aura);
        return;
    };
    first.take_healing(state);
    let index = state.unit_index(striker).expect("prepared striker");
    let controller = state.units[index].controller;
    if let Some(magic) = state.immediate_magic.as_mut() {
        magic.spend_strike_doublings(controller);
    }
    let first = strikes[0];
    let source = Source {
        card: first.source(),
        strike: Some(first),
        lethal: false,
        credit: Some((Cause::Damage, striker)),
        unit_source: None,
    };
    for &target in &targets {
        crate::catalog::identity_control::note_strike(state, striker, target);
        crate::catalog::area_effects::note_strike(state, striker, target);
    }
    let hits: smallvec::SmallVec<[_; 4]> = strikes.iter().copied().map(PreparedStrike::damage).collect();
    start::<TRACE, R>(
        state, source, hits,
        Return::AuraExpiry { aura, strikes }, registry, trace,
    );
}

fn start<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    source: Source,
    hits: impl IntoIterator<Item = (u16, i16)>,
    after: Return,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    // Players are asked about the units hit together in the order they entered.
    let mut hits: smallvec::SmallVec<[(u16, i16); 8]> = hits.into_iter().collect();
    hits.sort_by_key(|&(id, _)| id);
    if source.strike().is_some_and(PreparedStrike::has_modifiers) || damage_redirect::has_replacements(state) {
        Redirect::start::<TRACE, R>(
            state,
            hits,
            damage_redirect::After::Scripted { source, after },
            registry,
            trace,
        );
    } else {
        let hits = hits.into_iter().map(|(id, amount)| Hit::direct(id, amount));
        resolve::<TRACE, R>(state, source, after, hits, registry, trace);
    }
}

pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    source: Source,
    after: Return,
    hits: impl IntoIterator<Item = Hit>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut damage = if matches!(after, Return::SiteStrike { .. }) {
        DamageBatch::redirected_strike(state, source.card, hits, source.unit_source)
    } else {
        DamageBatch::build_from(state, source.card, hits, source.strike, source.unit_source)
    };
    damage.lethal_effect = source.lethal;
    ScriptedDamage {
        damage,
        card: Some(source.card),
        standalone: Vec::new(),
        credit: source.credit,
        after,
    }
    .advance::<TRACE, R>(state, registry, trace);
}

/// A replacement may suspend the same effect before prevention begins.
pub(crate) fn pending_return(state: &mut GameState) -> Option<&mut Return> {
    if let Some(pending) = state.scripted_damage.as_mut() {
        return Some(&mut pending.after);
    }
    state.damage_redirect.as_mut()?.scripted_return()
}

/// A parent that has more work can park it behind the same settlement
/// whether the damage stopped for a replacement or for prevention.
pub(crate) fn wait_for_choice(state: &mut GameState) -> bool {
    (pending_return(state).is_some() || state.area_effects.prompt.is_some() || state.rack.is_some()
        || crate::random::awaits_strike_discard(state))
        && (crate::resolution::death::executing_wave(state)
            || crate::resolution::death::wait_for_arrival(state))
}

impl ScriptedDamage {
    pub(crate) fn card(&self) -> Option<CardId> {
        pending_card(self.card?, self.is_strike(), &self.after)
    }

    pub(crate) fn is_strike(&self) -> bool {
        self.damage.strike().is_some() || matches!(self.after, Return::SiteStrike { .. })
    }

    pub(crate) fn player(&self) -> PlayerId {
        self.damage.chooser()
    }

    pub(crate) fn actions(&self, state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
        if player == self.player() {
            for choice in self.damage.choices() {
                out.extend(
                    choice
                        .effects(state)
                        .map(|effect| Action::ChooseDamagePrevention {
                            unit_id: choice.unit_id,
                            effect,
                        }),
                );
            }
        }
    }

    pub(crate) fn cancel(self, state: &mut GameState) {
        self.after.cancel(state);
    }

    fn advance<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let Some(card) = self.card else {
            if self.damage.awaiting_prevention(state) {
                state.scripted_damage = Some(Box::new(self));
            } else {
                crate::effects::finish_damage_batch(state, None, None, &self.standalone);
            }
            return;
        };
        if let Return::Splash(next) = &mut self.after {
            if let Some(damage) = self.damage.advance(state, card, self.credit, |_, id| next.damaged(id)) {
                state.scripted_damage = Some(Box::new(Self { damage, ..self }));
            } else {
                self.after.finish::<TRACE, R>(state, Vec::new(), registry, trace);
            }
            return;
        }
        let strike = self.damage.strike();
        let group = match &self.after {
            Return::StrikeGroup { strikes, .. } | Return::AuraExpiry { strikes, .. } => strikes.as_slice(),
            _ => &[],
        };
        let mut fatal_hits = 0usize;
        let mut site_credit = None;
        if let Some(damage) =
            self.damage
                .advance_group(state, card, self.credit, group, |state, recipient, amount| {
                    self.after.on_damage(state, card, recipient, amount);
                    if let Return::SiteStrike { attacker: Some(attacker) } = self.after {
                        site_credit = Some(crate::catalog::warp::StrikeCredit {
                            attacker,
                            damaged: [recipient].into_iter().collect(),
                        });
                    }
                    if matches!(self.after, Return::SummonPerFatalHit { .. })
                        && crate::effects::unit_is_fatally_damaged(state, recipient)
                    {
                        fatal_hits += 1;
                    }
                })
        {
            state.scripted_damage = Some(Box::new(Self { damage, ..self }));
            return;
        }
        if let Some(credit) = site_credit {
            crate::engine::settle_with_credit::<TRACE, R>(state, registry, trace, Some(&credit));
            return;
        }
        if let Return::SummonPerFatalHit { player, token, at } = self.after {
            for _ in 0..fatal_hits {
                crate::effects::summon_token(state, token, player, at.sq, at.region);
            }
        }
        let stretches = if !group.is_empty() {
            group.iter().flat_map(|s| s.rack_triggers(state)).collect()
        } else {
            strike.map_or_else(Vec::new, |strike| strike.rack_triggers(state))
        };
        if strike.is_some() {
            let after = crate::catalog::area_effects::AfterStrike::Damage(self.after, stretches);
            let hits = std::mem::take(&mut state.minion_conditions.splash_after_strike);
            if hits.is_empty() {
                after.resolve::<TRACE, R>(state, registry, trace);
            } else {
                super::splash::resolve::<TRACE, R>(state, hits, after, registry, trace);
            }
        } else {
            self.after.finish::<TRACE, R>(state, stretches, registry, trace);
        }
    }
}

pub(crate) fn card(source: Source, after: &Return) -> Option<CardId> {
    pending_card(source.card, source.strike.is_some() || matches!(after, Return::SiteStrike { .. }), after)
}

fn pending_card(card: CardId, strike: bool, after: &Return) -> Option<CardId> {
    if let Return::Spell(zone) | Return::StrikeGroup { spell: Some(zone), .. } = after {
        Some(zone.card())
    } else {
        (!strike).then_some(card)
    }
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let Action::ChooseDamagePrevention { unit_id, effect } = action else {
        return Err("choose a damage prevention effect");
    };
    let pending = state
        .scripted_damage
        .as_ref()
        .expect("pending scripted damage");
    if player != pending.player()
        || !pending.damage.choices().any(|choice| {
            choice.unit_id == unit_id && choice.effects(state).any(|allowed| allowed == effect)
        })
    {
        return Err("illegal damage prevention");
    }
    let mut pending = state.scripted_damage.take().unwrap();
    pending.damage.prevent(state, unit_id, effect);
    pending.advance::<TRACE, R>(state, registry, trace);
    Ok(())
}
