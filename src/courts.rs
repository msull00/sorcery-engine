use crate::cards::CardId;
use crate::effects::{EffectCtx, HookKind, TraceHit};
use crate::grid::{Loc, Region, bit, nearby_mask};
use crate::state::{GameState, PlayerId, Site, Unit};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct CourtDisable {
    controller: PlayerId,
    source_stamp: Option<u32>,
}

use crate::generated_rule_permissions::CourtRule::*;

// Compute once for a board scan. Only live surface artifacts affect their square.
fn blighted_squares(state: &GameState) -> u32 {
    state.artifacts.iter()
        .filter(|a| matches!(a.card.court_rule(),Some(DisableHostSite {surface_only}) if !surface_only || a.region==Region::Surface)
            && !state.artifact_silenced_by_acid_rain(a))
        .fold(0, |mask, a| mask | bit(a.sq))
}

pub(crate) fn disabled_sites(state: &GameState) -> u32 {
    let mut mask = blighted_squares(state);
    if !state.court_disables.is_empty() || crate::catalog::minion_turn_choices::has_frozen_targets(state) {
        for site in state.sites.iter().flatten() {
            if disabled_by_effect(state, site) {
                mask |= bit(site.sq);
            }
        }
    }
    mask
}

pub(crate) fn site_is_disabled(state: &GameState, site: &Site) -> bool {
    blighted_squares(state) & bit(site.sq) != 0 || disabled_by_effect(state, site)
}

fn disabled_by_effect(state: &GameState, site: &Site) -> bool {
    if crate::catalog::minion_turn_choices::site_frozen(state, site) {
        return true;
    }
    !state.court_disables.is_empty()
        && site.card.court()
        && state
            .court_disables
            .iter()
            .any(|effect| effect.source_stamp != Some(site.entered_at))
}

pub(crate) fn apply_to_unit(unit: &mut Unit, active: bool) {
    unit.court_disabled = active && unit.card.court();
    if unit.court_disabled {
        unit.ward = false;
        unit.stealth = false;
    }
}

pub(crate) fn overflow<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(DisableCourtsUntilNextStart {exclude_source}) = ctx.source_card.court_rule() else {return false};
    let Some(source) = state.sites[ctx.sq as usize] else {
        return true;
    };
    if site_is_disabled(state, &source) {
        return true;
    }
    state.court_disables.push(CourtDisable {
        controller: ctx.controller,
        source_stamp: exclude_source.then_some(source.entered_at),
    });
    for unit in &mut state.units {
        apply_to_unit(unit, true);
    }
    for site in state.sites.iter_mut().flatten() {
        if (!exclude_source || site.entered_at != source.entered_at) && site.card.court() {
            site.ward = false;
        }
    }
    if TRACE {
        trace.push(TraceHit {
            card: ctx.source_card,
            controller: ctx.controller,
            hook_kind: HookKind::Genesis,
        });
    }
    true
}

pub(crate) fn expire(state: &mut GameState, player: PlayerId) {
    if state.court_disables.is_empty() {
        return;
    }
    for index in (0..state.court_disables.len()).rev() {
        if state.court_disables[index].controller == player {
            state.court_disables.remove(index);
        }
    }
    if state.court_disables.is_empty() {
        for unit in &mut state.units {
            unit.court_disabled = false;
        }
    }
}

pub(crate) fn allows_knight_cast_without_threshold(state: &GameState) -> bool {
    use crate::sites::rules::SiteStaticRule::CastKnightNoThreshold;
    active_matching(state, |card| matches!(card.site_static_rule(), Some(CastKnightNoThreshold)))
        .next()
        .is_some()
}
fn active_matching(state:&GameState, accepts:impl Fn(CardId)->bool)->impl Iterator<Item=&Site>{
    let mut silence = None;
    state.sites.iter().flatten().filter(move |site| {
        !site.is_rubble
            && accepts(site.card)
            && *silence.get_or_insert_with(|| state.site_silence_mask()) & crate::grid::bit(site.sq)
                == 0
            && !state.acid_rain_at(site.sq)
    })
}

pub(crate) fn cast_cost(state: &GameState, player: PlayerId, card: &crate::cards::CardDef, caster: Option<Loc>) -> u16 {
    cast_cost_with_base(state, player, card, caster, u16::from(card.cost.unwrap_or(0)))
}

fn cast_cost_with_base(
    state: &GameState,
    player: PlayerId,
    card: &crate::cards::CardDef,
    caster: Option<Loc>,
    base: u16,
) -> u16 {
    let witch = u16::from(state.witch_curses.tax(player))
        + u16::from(crate::catalog::minion_entry::spell_tax(state, player));
    let courts = active_matching(state,|id| matches!(id.court_rule(),Some(SurchargeByRarity {..})))
        .filter_map(|site| match (site.card.court_rule()?,card.rarity) {
            (SurchargeByRarity {elite,..},crate::cards::Rarity::Elite)=>Some(elite),
            (SurchargeByRarity {unique,..},crate::cards::Rarity::Unique)=>Some(unique),
            _=>None,
        }).sum::<u16>();
    base + witch + courts + caster.map_or(0, |caster| {
        bells_surcharge(state, caster.sq, &[caster.region])
    })
}

#[derive(Clone, Copy)]
pub(crate) struct CastPrice {
    base: u16,
    reduction: u16,
}

impl CastPrice {
    pub(crate) fn fixed(self) -> u16 {
        self.base.saturating_sub(self.reduction)
    }

    pub(crate) fn with_variable(self, x: u16) -> Option<u16> {
        (u32::from(self.base) + u32::from(x))
            .saturating_sub(u32::from(self.reduction))
            .try_into()
            .ok()
    }

    pub(crate) fn max_variable(self, mana: u16) -> Option<u16> {
        let available = (u32::from(mana) + u32::from(self.reduction))
            .checked_sub(u32::from(self.base))?;
        Some(available.min(u32::from(u16::MAX)) as u16)
    }
}

pub(crate) fn cast_price(
    state: &GameState,
    player: PlayerId,
    card: &crate::cards::CardDef,
    at: Loc,
    caster: Option<&Unit>,
) -> CastPrice {
    cast_price_with_base(state, player, card, at, caster, u16::from(card.cost.unwrap_or(0)))
}

pub(crate) fn cast_price_with_base(
    state: &GameState,
    player: PlayerId,
    card: &crate::cards::CardDef,
    at: Loc,
    caster: Option<&Unit>,
    alternative_base: u16,
) -> CastPrice {
    let base = cast_cost_with_base(state, player, card, Some(at), alternative_base);
    let mut reduction = caster
        .filter(|caster| card.elements.0 & !caster.cast_elements != 0)
        .map_or(0, |caster| {
            state.artifacts.iter().filter(|artifact| {
                artifact.carried_by == Some(caster.id)
                    && !state.artifact_silenced_by_acid_rain(artifact)
            }).filter_map(|a| match a.card.court_rule()? {
                FirstNewElementDiscount {amount}=>Some(amount),_=>None,
            }).sum::<u16>()
        });
    reduction = reduction.saturating_add(crate::catalog::artifacts_avatars::templar_discount(
        state, player, card,
    ));
    reduction = reduction.saturating_add(crate::catalog::artifacts_avatars::mix_discount(
        state, caster, card,
    ));
    CastPrice { base, reduction }
}

pub(crate) fn site_cast_cost(state: &GameState, player: PlayerId, card: &crate::cards::CardDef, sq: u8) -> u16 {
    // A site is present at its surface and subsurface even when a spell declares only one.
    let subsurface = if state.terrain_masks().water & bit(sq) != 0 {
        Region::Underwater
    } else {
        Region::Underground
    };
    (cast_cost(state, player, card, None) + bells_surcharge(state, sq, &[Region::Surface, subsurface]))
        .saturating_sub(crate::casting::site_spellcaster::next_magic_discount(state, sq))
}

fn bells_surcharge(state: &GameState, sq: u8, regions: &[Region]) -> u16 {
    let mut nearby = None;
    let bells = state.artifacts.iter().filter_map(|artifact| {
        let CasterSurcharge {nearby:amount}=artifact.card.court_rule()? else {return None};
        (regions.contains(&artifact.region)
            && !state.artifact_silenced_by_acid_rain(artifact)
            && *nearby.get_or_insert_with(|| nearby_mask(sq, state.edges_connected())) & bit(artifact.sq) != 0).then_some(amount)
    });
    bells.sum()
}

pub(crate) fn record_spell_cast(
    state: &mut GameState, player: PlayerId, card: crate::cards::CardId, caster: Option<usize>,
) {
    let elements = card.def().elements.0;
    state.non_fire_casts[usize::from(player)] |= elements & crate::cards::Elements::FIRE == 0;
    state.air_thresholds_cast_this_turn[usize::from(player)] =
        state.air_thresholds_cast_this_turn[usize::from(player)]
            .saturating_add(card.def().thresholds.air);
    crate::catalog::artifacts_avatars::consume_mix_buffs(state, caster, card.def());
    if card.is_knight_sir_or_dame() {
        state.templar_discount_used_turn[usize::from(player)] = Some(state.turn);
    }
    if let Some(index) = caster {
        crate::resting::mark(state,state.units[index].id);
        let unit = &mut state.units[index];
        if unit.is_avatar {
            unit.spells_cast_this_turn = unit.spells_cast_this_turn.saturating_add(1);
        }
        unit.cast_elements |= elements;
        unit.begin_interaction();
    }
}
