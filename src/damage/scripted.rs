//! Damage and strike continuations for effects outside combat and flight.

use crate::cards::{CardId, CardType};
use crate::damage::prevention::DamageBatch;
use crate::damage::redirect::{self as damage_redirect, Hit, Redirect};
use crate::ecs::credit::Cause;
use crate::effects::{EffectCtx, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, PreparedStrike};
use crate::catalog::rack::AfterStrike;
use crate::state::{GameState, PlayerId, UNIT_CAPACITY};
use crate::unit_magic::FinalZone;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Return {
    Spell(FinalZone),
    CastReaction,
    /// Trigger only on the original recipient after redirection and prevention.
    HealOnDamage { player: PlayerId, target: u16, minimum: i16, heal: i16 },
    UntapOnDamage { target: u16, minimum: i16 },
    SummonPerFatalHit { player: PlayerId, token: CardId, at: crate::grid::Loc },
    Settlement,
    SiteActivation { card: CardId, owner: PlayerId },
    Sacrifice {
        site: CardId,
        owner: PlayerId,
        entry: Option<Box<(crate::summon::EntryBatch, crate::summon::Arrival)>>,
    },
    /// The suspended caller owns custody and state-based settlement.
    Caller,
    /// A suspended sequence owns its own final zone. A standalone group
    /// owns the spell until damage, interruptions and deaths have settled.
    StrikeGroup {
        strikes: Vec<PreparedStrike>,
        spell: Option<FinalZone>,
        /// Standalone abilities have no suspended spell sequence to settle deaths.
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
        standalone: bool,
    },
    Allocation { controller: PlayerId, disable: Vec<u16> },
    EndTurnDamage(u16),
    Movement(Box<crate::movement::spell::AfterFire>),
    SiteGenesis(Box<crate::ecs::site_genesis::SiteGenesis>),
    Sentinel(u16),
    AuraExpiry { aura: u16, striker: u16, targets: smallvec::SmallVec<[u16; 4]> },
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
            Self::Movement(after) => after.finish_depth(state),
            Self::CastReaction
            | Self::HealOnDamage { .. }
            | Self::UntapOnDamage { .. }
            | Self::SummonPerFatalHit { .. }
            | Self::Caller
            | Self::StrikeGroup { spell: None, .. }
            | Self::Settlement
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
        if let Self::Allocation { controller, disable } = self {
            return crate::catalog::damage_allocation::after_damage::<TRACE, R>(
                state, controller, disable, registry, trace,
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
            Self::Caller | Self::StrikeGroup { spell: None, .. } => AfterStrike::Sequence,
            Self::Spell(zone) | Self::StrikeGroup { spell: Some(zone), .. } => AfterStrike::Spell(zone),
            Self::CastReaction => AfterStrike::CastReaction,
            Self::HealOnDamage { .. }
            | Self::UntapOnDamage { .. }
            | Self::SummonPerFatalHit { .. }
            | Self::Sacrifice { .. }
            | Self::SiteActivation { .. }
            | Self::Allocation { .. }
            | Self::Settlement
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
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Source {
    card: CardId,
    strike: Option<PreparedStrike>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    lethal: bool,
    credit: Option<(Cause, u16)>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    unit_source: Option<crate::damage::prevention::UnitSource>,
}

impl Source {
    pub(crate) fn is_strike(&self) -> bool {
        self.strike.is_some()
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct ScriptedDamage {
    damage: DamageBatch<UNIT_CAPACITY>,
    card: CardId,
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
    // A detached callback without a retained death-wave owner cannot yield.
    if state.settling_deaths && state.death_flow.is_none() && !crate::resolution::death::executing_wave(state) {
        crate::effects::deal_damage_from(state, site.card, [(target, amount)]);
        return;
    }
    let ctx = EffectCtx {
        source_card: site.card,
        source_unit: None,
        controller: site.controller,
        sq: site.sq,
        region,
        target_unit: None,
        target_sq: None,
    };
    start_effect::<TRACE, R>(state, ctx, [(target, amount)], Return::Settlement, registry, trace);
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
    let Some(stealth) = state.unit_index(striker).map(|slot| state.units[slot].stealth) else { return };
    let strikes: Vec<_> = PreparedStrike::begin(state, striker, target).into_iter().collect();
    if let Some(slot) = state.unit_index(striker) {
        state.units[slot].stealth = stealth;
    }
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
    let mut strikes: smallvec::SmallVec<[PreparedStrike; 4]> = targets
        .iter()
        .filter_map(|&target| PreparedStrike::prepare(state, striker, target))
        .collect();
    if strikes.is_empty() {
        crate::turn::aura::remove(state, aura);
        return;
    }
    let index = state.unit_index(striker).expect("prepared striker");
    PreparedStrike::double_next(state, index, &mut strikes);
    let first = strikes[0];
    let source = Source {
        card: first.source(),
        strike: Some(first),
        lethal: false,
        credit: Some((Cause::Damage, striker)),
        unit_source: None,
    };
    for &target in &targets {
        crate::catalog::area_effects::note_strike(state, striker, target);
    }
    state.units[index].interact();
    start::<TRACE, R>(
        state, source, strikes.into_iter().map(PreparedStrike::damage),
        Return::AuraExpiry { aura, striker, targets }, registry, trace,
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
    if damage_redirect::has_replacements(state) {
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
    let mut damage = DamageBatch::build_from(
        state,
        source.card,
        hits,
        source.strike,
        source.unit_source,
    );
    damage.lethal_effect = source.lethal;
    ScriptedDamage {
        damage,
        card: source.card,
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

impl ScriptedDamage {
    pub(crate) fn card(&self) -> Option<CardId> {
        pending_card(self.card, self.is_strike(), &self.after)
    }

    pub(crate) fn is_strike(&self) -> bool {
        self.damage.strike().is_some()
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
        self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let strike = self.damage.strike();
        let group = match &self.after {
            Return::StrikeGroup { strikes, .. } => strikes.as_slice(),
            _ => &[],
        };
        let mut fatal_hits = 0usize;
        if let Some(damage) =
            self.damage
                .advance_group(state, self.card, self.credit, group, |state, recipient, amount| {
                    self.after.on_damage(state, self.card, recipient, amount);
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
        if let Return::SummonPerFatalHit { player, token, at } = self.after {
            for _ in 0..fatal_hits {
                crate::effects::summon_token(state, token, player, at.sq, at.region);
            }
        }
        let stretches = if let Return::AuraExpiry { striker, targets, .. } = &self.after {
            let mut stretches = Vec::new();
            for &target in targets {
                crate::catalog::rack::capture(state, *striker, target, &mut stretches);
            }
            stretches
        } else if !group.is_empty() {
            group.iter().flat_map(|s| s.rack_triggers(state)).collect()
        } else {
            strike.map_or_else(Vec::new, |strike| strike.rack_triggers(state))
        };
        if strike.is_some() && crate::catalog::area_effects::interrupt::<TRACE>(state, trace) {
            crate::catalog::area_effects::suspend(state,
                crate::catalog::area_effects::AfterStrike::Damage(self.after, stretches));
            return;
        }
        self.after.finish::<TRACE, R>(state, stretches, registry, trace);
    }
}

pub(crate) fn card(source: Source, after: &Return) -> Option<CardId> {
    pending_card(source.card, source.strike.is_some(), after)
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
