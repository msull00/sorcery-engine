//! Cards that declare costs or choices as they are cast.
//!
//! The declaration mechanic lives in `cast_costs`. Typed terms are lowered in codegen. This module evaluates selectors and
//! commits the selected result.

use crate::cards::{CardType, Rarity};
use crate::casting::costs::{Candidate, CostSubject, Facts};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::generated_cards::MORTAL_MINION_TYPE;
use crate::grid::Loc;
use crate::state::{GameState, PlayerId};
use smallvec::SmallVec;

/// Ordinary is 1 and Unique is 4. Zero is below every card.
pub(crate) fn rarity_rank(rarity: Rarity) -> u8 {
    match rarity {
        Rarity::Ordinary => 1,
        Rarity::Exceptional => 2,
        Rarity::Elite => 3,
        Rarity::Unique => 4,
    }
}

impl CostSubject {
    pub(crate) fn accepts(self, state: &GameState, facts: &Facts, who: &Candidate) -> bool {
        match self {
            Self::AtDestination => {
                matches!((who.unit, facts.dest), (Some(unit), Some(at)) if crate::ecs::geometry::occupies(state, unit, at))
            }
            Self::Minion => who.card.def().cast_type() == CardType::Minion,
            Self::Site => who.card.def().card_type == CardType::Site,
            Self::KnightSirOrDame => who.card.is_knight_sir_or_dame(),
            Self::CarriedTreasure => who.carried && who.card.treasure_token(),
            Self::AccordOrMortal => {
                who.card.accord_object()
                    || who
                        .unit
                        .is_some_and(|u| state.effective_minion_types(u) & MORTAL_MINION_TYPE != 0)
            }
        }
    }
}

pub(crate) enum CastResult {
    CopyOffered,
    NextSpellLife(u8),
    DamageChosen(i16),
    RevealToHandThenShuffle { cap: u32 },
    AtopSites(&'static [crate::catalog::area_effects::Grid]),
}

/// Units nearby the previous target, in the caster's region, that Magic can still target.
pub(crate) fn chain_targets(
    state: &GameState,
    caster: &crate::state::Unit,
    first: Option<u16>,
    chosen: &[u16],
) -> SmallVec<[u16; 8]> {
    let mut out = SmallVec::new();
    let Some(previous) = chosen
        .last()
        .copied()
        .or(first)
        .and_then(|id| state.unit_index(id))
    else {
        return out;
    };
    let previous = &state.units[previous];
    let here = Loc {
        sq: caster.sq,
        region: caster.region,
    };
    for unit in &state.units {
        if Some(unit.id) != first
            && !chosen.contains(&unit.id)
            && crate::ecs::geometry::in_proximity(state, previous, unit, true)
            && crate::ecs::geometry::shares_region(state, here, unit)
            && state.can_see_unit(caster, unit)
            && !state.unit_protected_from_magic(unit)
        {
            out.push(unit.id);
        }
    }
    out
}

/// Shared cast preamble: trace, replay diagnostic, resolved zone and kill credit.
fn begin<const TRACE: bool>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    trace: &mut Vec<TraceHit>,
) -> crate::unit_magic::FinalZone {
    let card = ctx.source_card;
    if TRACE {
        trace.push(TraceHit {
            card,
            controller: ctx.controller,
            hook_kind: HookKind::Cast,
        });
    }
    #[cfg(feature = "ecs-replay")]
    crate::ecs::snapshot::cast_route(card, "Native", card.def().name);
    let zone = crate::unit_magic::FinalZone::resolved(card, owner, copied);
    state
        .kill_credit
        .record(crate::ecs::credit::Cause::Magic, ctx.source_unit, None);
    zone
}

pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    use CastResult::*;
    let Some(outcome) = ctx.source_card.payment_result() else {
        return false;
    };
    if let AtopSites(grids) = outcome {
        return crate::catalog::area_effects::damage_ordered_sites::<TRACE, R>(
            state, ctx, owner, copied, registry, trace, grids,
        );
    }
    let zone = begin::<TRACE>(state, ctx, owner, copied, trace);
    match outcome {
        NextSpellLife(rate) => {
            crate::casting::costs::arm_blood_mana(state, ctx.controller, rate);
            zone.transfer(state);
            crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        DamageChosen(damage) => {
            let extra = crate::casting::costs::take_targets(state, ctx.controller, ctx.source_card);
            let hits: SmallVec<[(u16,i16);8]> = ctx
                .target_unit
                .into_iter()
                .chain(
                    extra
                        .into_iter()
                        .filter(|id| state.unit_index(*id).is_some()),
                )
                .map(|id| (id, damage))
                .collect();
            crate::damage::scripted::start_effect::<TRACE, R>(
                state,
                ctx,
                hits,
                crate::damage::scripted::Return::Spell(zone),
                registry,
                trace,
            );
        }
        RevealToHandThenShuffle { cap } => {
            let rank = state
                .units
                .iter()
                .filter(|u| {
                    u.controller == ctx.controller && state.effective_minion_types(u) & cap != 0
                })
                .map(|u| rarity_rank(u.card.def().rarity))
                .max()
                .unwrap_or(0);
            crate::search::start::<TRACE, R>(
                state,
                ctx,
                crate::search::Filter::AtMostRarity(rank),
                Some(zone),
                registry,
                trace,
            );
        }
        CopyOffered | AtopSites(_) => unreachable!("not a direct spell result"),
    }
    true
}
