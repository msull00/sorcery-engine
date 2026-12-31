//! Catalog implementations for Sites and Auras.
use crate::sites::rules::{AuraFieldRule, SiteIncome};
use crate::cards::{CardId, CardType, Elements, Rarity, Thresholds};
use crate::ecs::geometry;
use crate::ecs::lifecycle;
use crate::ecs::{forms, site_genesis::Occurrence};
use crate::effects::{
    Duration, HookKind, ScriptRegistry, TraceHit, destroy_site,
    flood_sites, lose_avatar_life,
};
use crate::generated_cards::{
    ANGEL_MINION_TYPE, FAERIE_MINION_TYPE, MORTAL_MINION_TYPE,
};
use crate::grid::{GRID_H, GRID_W, Region, adjacent_mask, bit, nearby_mask};
use crate::state::{Artifact, Aura, GameState, PlayerId, Site, Unit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SiteAuraStaticRule {
    DisableSurfacePermanents,
    PreventArtifactDropAndDamageBearer { damage: i16 },
    RestrictAvatars,
    GrantSpellcasterHere,
    PreventSiteAndMinionAttacks,
}

pub(crate) fn site_active(state: &GameState, site: &Site) -> bool {
    site_active_with_silence(state, site, &mut None)
}

/// Reuse the mask only while enumerating sites on one immutable position.
pub(crate) fn site_active_with_silence(
    state: &GameState, site: &Site, silence: &mut Option<u32>,
) -> bool {
    (!site.is_rubble || !site.is_rubble_token())
        && *silence.get_or_insert_with(|| state.site_silence_mask()) & bit(site.sq) == 0
        && !crate::courts::site_is_disabled(state, site)
}

fn aura_covers_unit(state: &GameState, aura: &Aura, unit: &Unit, surface_only: bool) -> bool {
    geometry::locations(state, unit).any(|at| {
        at.region != Region::Void
            && (!surface_only || at.region == Region::Surface)
            && aura.sq_mask & bit(at.sq) != 0
            && state.sites[usize::from(at.sq)].is_some()
    })
}

fn site_mask_for(state: &GameState, sq_mask: u32) -> u32 {
    let mut sites = 0u32;
    let mut m = sq_mask;
    while m != 0 {
        let sq = m.trailing_zeros() as usize;
        m &= m - 1;
        if state.sites[sq].is_some() {
            sites |= bit(sq as u8);
        }
    }
    sites
}

// ---------------------------------------------------------------------------
// Aura rules: summoning, static power, disables, Sphere of Animosity,
// Cursed Iron, A Midsummer Night's Dream, Ablaze / Drowning start triggers.
// ---------------------------------------------------------------------------

impl AuraFieldRule {
    // Summons use printed traits. Power uses the live unit at the power layer.
    fn accepts(self, elements: Elements, evil: impl FnOnce() -> bool) -> bool {
        match self {
            Self::AlliedEarthBuff => elements.0 & Elements::EARTH != 0,
            Self::AlliedFireBuff => elements.0 & Elements::FIRE != 0,
            Self::AlliedEvilBuff => evil(),
            Self::SummonAnyMinion => true,
            Self::MidsummerFaerieMortal => false,
        }
    }
}

pub(crate) fn aura_summon_sites(state: &GameState, player: PlayerId, card: CardId) -> u32 {
    if card.def().cast_type() != CardType::Minion {
        return 0;
    }
    let elements = card.def().elements;
    let is_evil = state.evil_in_hand(player, card);
    let mut extra = 0u32;
    for aura in &state.auras {
        if forms::aura_abilities_suppressed(state, aura) || forms::aura_controller(state, aura) != player {
            continue;
        }
        if aura.card.aura_summon_rule().is_some_and(|rule| rule.accepts(elements, || is_evil)) {
            extra |= site_mask_for(state, aura.sq_mask);
        }
    }
    extra
}

pub(crate) fn aura_power_bonus(state: &GameState, unit: &Unit) -> i16 {
    if unit.is_avatar {
        return 0;
    }
    let controller = unit.before_conditional_control();
    let elements = state.unit_elements(unit);
    let mut bonus = 0i16;
    for aura in &state.auras {
        let Some(rule) = aura.card.aura_field_rule() else { continue };
        if forms::aura_abilities_suppressed(state, aura) {
            continue;
        }
        match rule {
            rule if controller == forms::aura_controller(state, aura)
                && rule.accepts(elements, || state.treats_as_evil(unit, controller))
                && aura_covers_unit(state, aura, unit, false) =>
            {
                bonus += 1;
            }
            AuraFieldRule::MidsummerFaerieMortal
                if state.belongs_to(unit, FAERIE_MINION_TYPE)
                    && geometry::shares_aura_location(state, unit, aura.sq_mask) =>
            {
                let mortals_here = state
                    .units
                    .iter()
                    .filter(|other| {
                        !other.is_avatar
                            && state.belongs_to(other, MORTAL_MINION_TYPE)
                            && geometry::shares_aura_location(state, other, aura.sq_mask)
                    })
                    .count() as i16;
                bonus += mortals_here;
            }
            _ => {}
        }
    }
    bonus
}

/// An animated Man-made Ice Age is a minion that its own effect disables. That
/// effect has begun by then, so it stays (Codex, Ordering Ongoing Effects).
fn disables_permanents(state: &GameState, aura: &Aura) -> bool {
    aura.card.site_aura_static_rule() == Some(SiteAuraStaticRule::DisableSurfacePermanents)
        && aura.animation.and_then(|_| state.unit_index(aura.id)).is_none_or(|index| {
            let form = &state.units[index];
            !form.silenced && !form.independently_disabled()
                && (form.suppress_disables || !super::site_modifiers::unit_disabled_by_site(state, form))
        })
}

pub(crate) fn aura_disables_unit(state: &GameState, unit: &Unit) -> bool {
    if unit.is_avatar {
        return false;
    }
    state.auras.iter().any(|aura| {
        if disables_permanents(state, aura) {
            return aura_covers_unit(state, aura, unit, true);
        }
        if forms::aura_abilities_suppressed(state, aura) {
            return false;
        }
        if aura.card.aura_field_rule()
            == Some(AuraFieldRule::MidsummerFaerieMortal)
        {
            state.belongs_to(unit, MORTAL_MINION_TYPE) && geometry::shares_aura_location(state, unit, aura.sq_mask)
        } else {
            false
        }
    })
}

fn active_aura_rule_at(state: &GameState, sq: u8, pred: impl Fn(SiteAuraStaticRule) -> bool) -> bool {
    let square = bit(sq);
    state.auras.iter().any(|aura| {
        aura.sq_mask & square != 0
            && !forms::aura_abilities_suppressed(state, aura)
            && aura.card.site_aura_static_rule().is_some_and(&pred)
    })
}

pub(crate) fn aura_disables_artifact(state: &GameState, artifact: &Artifact) -> bool {
    artifact.region == Region::Surface
        && state.sites[usize::from(artifact.sq)].is_some()
        && state.auras.iter().any(|aura| aura.sq_mask & bit(artifact.sq) != 0 && disables_permanents(state, aura))
}

pub(crate) fn cursed_iron_blocks_drop(state: &GameState, artifact: &Artifact) -> bool {
    artifact.region == geometry::aura_location(state, artifact.sq).region
        && active_aura_rule_at(state, artifact.sq, |r| {
            matches!(r, SiteAuraStaticRule::PreventArtifactDropAndDamageBearer { .. })
        })
}

pub(crate) fn sphere_of_animosity_mask(state: &GameState, unit: &Unit) -> Option<u32> {
    if !unit.is_avatar {
        return None;
    }
    let mut allowed: Option<u32> = None;
    for aura in &state.auras {
        if aura.card.site_aura_static_rule() == Some(SiteAuraStaticRule::RestrictAvatars)
            && !forms::aura_abilities_suppressed(state, aura)
            && geometry::shares_aura_location(state, unit, aura.sq_mask)
        {
            allowed = Some(match allowed {
                Some(prev) => prev & aura.sq_mask,
                None => aura.sq_mask,
            });
        }
    }
    allowed
}

/// Whether a Sphere of Animosity keeps the avatar out of a new location in `squares`. A teleport or a push can't take
/// it out either, but a moving site can.
pub(crate) fn sphere_blocks_entry(state: &GameState, unit: &Unit, squares: u32) -> bool {
    sphere_of_animosity_mask(state, unit)
        .is_some_and(|sphere| squares & !geometry::occupied_squares(unit) & !sphere != 0)
}

pub(crate) fn sphere_blocks_heal(state: &GameState, avatar: &Unit) -> bool {
    sphere_of_animosity_mask(state, avatar).is_some()
}

pub(crate) fn sphere_blocks_defend(state: &GameState, target: &Unit) -> bool {
    sphere_of_animosity_mask(state, target).is_some()
}

pub(crate) fn midsummer_sba(state: &mut GameState) {
    let mut dispel = smallvec::SmallVec::<[u16; 4]>::new();
    for aura in &state.auras {
        if aura.card.aura_field_rule()
            != Some(AuraFieldRule::MidsummerFaerieMortal)
            || forms::aura_abilities_suppressed(state, aura)
        {
            continue;
        }
        let has_faerie = state.units.iter().any(|unit| {
            !unit.is_avatar
                && !unit.marked_for_death
                && state.belongs_to(unit, FAERIE_MINION_TYPE)
                && geometry::shares_aura_location(state, unit, aura.sq_mask)
        });
        if !has_faerie {
            dispel.push(aura.id);
        }
    }
    for id in dispel {
        crate::turn::aura::remove(state, id);
    }
}

pub(crate) fn is_ablaze_or_drowning_aura(card: CardId) -> bool {
    card.start_destroy_aura().is_some()
}

pub(crate) fn resolve_ablaze_or_drowning<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    aura_id: u16,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(aura) = state.auras.iter().copied().find(|aura| aura.id == aura_id) else {
        return;
    };
    if forms::aura_abilities_suppressed(state, &aura) {
        return;
    }
    let Some(kind) = aura.card.start_destroy_aura() else {
        return;
    };
    let controller = forms::aura_controller(state, &aura);
    if TRACE {
        trace.push(TraceHit {
            card: aura.card,
            controller,
            hook_kind: HookKind::StartOfTurn,
        });
    }
    let mask = aura.sq_mask;
    match kind {
        crate::sites::rules::StartDestroyAura::SurfaceMinionsAndSites
        | crate::sites::rules::StartDestroyAura::AllAndArtifacts => {
            state.begin_destruction();
            let everything_here = kind == crate::sites::rules::StartDestroyAura::AllAndArtifacts;
            let mut victims = smallvec::SmallVec::<[usize; 8]>::new();
            for (index, unit) in state.units.iter().enumerate() {
                let here = if everything_here {
                    geometry::shares_aura_location(state, unit, mask)
                } else {
                    aura_covers_unit(state, &aura, unit, true)
                };
                if !unit.is_avatar && here {
                    victims.push(index);
                }
            }
            for index in victims {
                state.units[index].request_destruction();
            }
            for sq in geometry::squares(mask) {
                destroy_site::<TRACE>(state, sq, controller, trace);
                if everything_here {
                    let at = geometry::aura_location(state, sq);
                    lifecycle::dispel_at(state, at)
                        .expect("destroyed artifacts and auras must fit their owners' cemeteries");
                }
            }
            if !everything_here {
                crate::turn::aura::remove(state, aura_id);
            }
        }
        crate::sites::rules::StartDestroyAura::DestroyFloodSubmerge => {
            let mut rubble = 0;
            for sq in geometry::squares(mask) {
                destroy_site::<TRACE>(state, sq, controller, trace);
                if state.sites[usize::from(sq)].is_some_and(|site| site.is_rubble_token()) {
                    rubble |= bit(sq);
                }
            }
            flood_sites::<TRACE>(state, rubble, controller, Duration::Permanent, trace);
            let flooded = rubble & state.terrain_masks().water;
            crate::movement::subsurface::occupants::<TRACE>(
                state,
                controller,
                flooded,
                Region::Underwater,
                0,
                trace,
            );
            crate::turn::aura::remove(state, aura_id);
        }
    }
}

pub(crate) fn cursed_iron_end_hits(state: &GameState) -> Vec<(Aura, u16)> {
    let mut hits = Vec::new();
    for &aura in &state.auras {
        let Some(SiteAuraStaticRule::PreventArtifactDropAndDamageBearer { .. }) =
            aura.card.site_aura_static_rule()
        else {
            continue;
        };
        if forms::aura_abilities_suppressed(state, &aura) {
            continue;
        }
        for artifact in &state.artifacts {
            if artifact.region == geometry::aura_location(state, artifact.sq).region
                && aura.sq_mask & bit(artifact.sq) != 0
                && let Some(bearer_id) = artifact.carried_by
            {
                hits.push((aura, bearer_id));
            }
        }
    }
    hits
}

// ---------------------------------------------------------------------------
// Site rules: mana, thresholds, static abilities, combat, casting, genesis.
// ---------------------------------------------------------------------------

fn in_back_row(sq: u8, controller: PlayerId) -> bool {
    let row = usize::from(sq) / GRID_W;
    if controller == 0 {
        row == 0
    } else {
        row == GRID_H - 1
    }
}

fn adjacent_to_void(state: &GameState, sq: u8) -> bool {
    let mut adj = adjacent_mask(sq, state.edges_connected());
    while adj != 0 {
        let neighbor = adj.trailing_zeros() as usize;
        adj &= adj - 1;
        if state.sites[neighbor].is_none() {
            return true;
        }
    }
    false
}

pub(crate) fn site_is_empty(state: &GameState, sq: u8) -> bool {
    let square = bit(sq);
    !state.units.iter().any(|u| geometry::occupied_squares(u) & square != 0)
        && !state.artifacts.iter().any(|a| a.sq == sq)
        && !state.auras.iter().any(|a| a.sq_mask & square != 0)
}

pub(crate) fn site_provides_printed_mana_and_affinity(
    state: &GameState,
    site: &Site,
    silenced: bool,
) -> bool {
    if silenced {
        return true;
    }
    if site.card.site_modifier() == Some(crate::sites::rules::SiteModifier::ManaOnlyWhenEmpty) {
        return site_is_empty(state, site.sq);
    }
    match site.card.site_income() {
        SiteIncome::BackRow => in_back_row(site.sq, site.controller),
        SiteIncome::AdjacentVoid => adjacent_to_void(state, site.sq),
        _ => true,
    }
}

pub(crate) fn site_extra_mana(state: &GameState, site: &Site, player: PlayerId) -> u16 {
    match site.card.site_income() {
        SiteIncome::SharedWithWater => u16::from(state.thresholds_of(site.controller).water >= 1),
        SiteIncome::Shared if site.controller != player => 1,
        SiteIncome::UniqueEnemyDead if site.controller == player => state.controlled_cemetery(1 - player)
            .iter()
            .filter(|card| {
                card.def().cast_type() == CardType::Minion && card.def().rarity == Rarity::Unique
            })
            .count() as u16,
        _ => 0,
    }
}

pub(crate) fn site_affinity_override(
    state: &GameState,
    site: &Site,
    mut affinity: Thresholds,
    silenced: bool,
) -> Thresholds {
    if !site_provides_printed_mana_and_affinity(state, site, silenced)
    {
        affinity = Thresholds::default();
    }
    if !silenced
        && let Some(crate::generated_rule_permissions::SiteEvent::NearbyAngelOrWardAffinity{air,earth,fire,water})=site.card.site_event()
        && empyrean_active(state, site)
    {
        affinity = Thresholds {air,earth,fire,water};
    }
    affinity
}

fn empyrean_active(state: &GameState, site: &Site) -> bool {
    let near = nearby_mask(site.sq, state.edges_connected());
    let has_angel_or_warded_unit = state.units.iter().any(|unit| {
        unit.controller == site.controller
            // The effective type lookup checks artifact protection. That needs
            // this site's terrain, so use the Angel grant from the type layer.
            && (unit.ward || (!unit.is_avatar && (unit.minion_types() & ANGEL_MINION_TYPE != 0 || unit.granted_angel)))
            // `geometry::locations` needs the terrain, and the terrain can need this site's affinity.
            && if unit.footprint.is_none() {
                unit.region != Region::Void && near & bit(unit.sq) != 0
            } else {
                geometry::squares(near & geometry::occupied_squares(unit)).any(|sq| state.sites[usize::from(sq)].is_some())
            }
    });
    if has_angel_or_warded_unit {
        return true;
    }
    state.sites.iter().flatten().any(|other| {
        other.controller == site.controller && other.ward && near & bit(other.sq) != 0
    })
}

pub(crate) fn apply_threshold_sites(
    state: &GameState,
    player: PlayerId,
    th: &mut Thresholds,
    auras: &crate::sites::rules::WaterAuras,
    silence: &mut Option<u32>,
) {
    let mut has_scoria = false;
    let mut has_tundra = false;
    for site in state.sites.iter().flatten() {
        if site.is_rubble || crate::courts::site_is_disabled(state, site) {
            continue;
        }
        let silenced = *silence.get_or_insert_with(|| state.site_silence_mask()) & bit(site.sq) != 0;
        if silenced {
            continue;
        }
        if site.controller != player {
            if site.card.site_income() == SiteIncome::Shared {
                th.add(state.site_affinity(site, auras, silence));
            }
            continue;
        }
        match site.card.site_static_rule() {
            Some(crate::sites::rules::SiteStaticRule::EqualizeEarthFire) => has_scoria = true,
            Some(crate::sites::rules::SiteStaticRule::EqualizeAirWater) => has_tundra = true,
            _ => {}
        }
    }
    if has_scoria {
        let best = th.earth.max(th.fire);
        th.earth = best;
        th.fire = best;
    }
    if has_tundra {
        let best = th.air.max(th.water);
        th.air = best;
        th.water = best;
    }
}

pub(crate) fn site_grants_spellcaster(state: &GameState, unit: &Unit) -> bool {
    !unit.is_avatar
        && geometry::locations(state, unit).any(|at| {
            at.region != Region::Void
                && state.sites[usize::from(at.sq)].is_some_and(|site| {
                    site.card.site_aura_static_rule()
                        == Some(SiteAuraStaticRule::GrantSpellcasterHere)
                        && site_active(state, &site)
                })
        })
        && !state.unit_ignores_site_abilities(unit)
}

/// The two Grounds affect Evil even without a controller. In that case
/// neither player's effects that only treat a minion as Evil apply.
pub(crate) fn ground_affects(state: &GameState, site: &Site, unit: &Unit) -> bool {
    site_active(state, site) && if site.is_rubble {
        state.intrinsically_evil(unit)
    } else {
        state.treats_as_evil(unit, site.controller)
    }
}

pub(crate) fn site_sets_zero_power(state: &GameState, unit: &Unit) -> bool {
    geometry::locations(state, unit).any(|at| {
        at.region != Region::Void
            && state.sites[usize::from(at.sq)].is_some_and(|site| {
                site.card.site_static_rule()
                    == Some(crate::sites::rules::SiteStaticRule::EvilNoPowerHere)
                    && ground_affects(state, &site, unit)
            })
    }) && !state.unit_ignores_site_abilities(unit)
}

pub(crate) fn adjust_healing(state: &GameState, recipient: &Unit, amount: i16) -> i16 {
    let mut healed = amount;
    for site in state.sites.iter().flatten() {
        if site.card.site_static_rule() == Some(crate::sites::rules::SiteStaticRule::HalveHealing)
            && site_active(state, site)
        {
            if state.unit_protected_from_non_unit(recipient)
                || state.unit_ignores_site_abilities(recipient)
            {
                return amount;
            }
            healed /= 2;
        }
    }
    healed
}

pub(crate) fn site_cast_locations(state: &GameState, card: CardId) -> u32 {
    if card.def().cast_type() != CardType::Minion {
        return 0;
    }
    let mut mask = 0u32;
    for site in state.sites.iter().flatten() {
        if !site_active(state, site) {
            continue;
        }
        match site.card.site_static_rule() {
            Some(crate::sites::rules::SiteStaticRule::CastMinionDiscountOne) => mask |= bit(site.sq),
            Some(crate::sites::rules::SiteStaticRule::CastKnightNoThreshold)
                if card.is_knight_sir_or_dame() =>
            {
                mask |= bit(site.sq)
            }
            _ => {}
        }
    }
    mask
}

pub(crate) fn site_cast_discount_and_no_threshold(
    state: &GameState,
    card: CardId,
    sq: u8,
) -> (u16, bool) {
    let Some(site) = state.sites[usize::from(sq)].filter(|site| site_active(state, site)) else {
        return (0, false);
    };
    match site.card.site_static_rule() {
        Some(crate::sites::rules::SiteStaticRule::CastMinionDiscountOne)
            if card.def().cast_type() == CardType::Minion =>
        {
            (1, false)
        }
        Some(crate::sites::rules::SiteStaticRule::CastKnightNoThreshold)
            if card.def().cast_type() == CardType::Minion && card.is_knight_sir_or_dame() =>
        {
            (0, true)
        }
        _ => (0, false),
    }
}

pub(crate) fn dome_protects_site(state: &GameState, sq: u8) -> bool {
    state.sites[usize::from(sq)].is_some_and(|site| {
        site.card.site_aura_static_rule()
            == Some(SiteAuraStaticRule::PreventSiteAndMinionAttacks)
            && site_active(state, &site)
    })
}

pub(crate) fn dome_protects_unit(state: &GameState, target: &Unit) -> bool {
    !target.is_avatar
        && geometry::locations(state, target).any(|at| {
            at.region != Region::Void
                && state.sites[usize::from(at.sq)].is_some_and(|site| {
                    site.card.site_aura_static_rule()
                        == Some(SiteAuraStaticRule::PreventSiteAndMinionAttacks)
                        && site_active(state, &site)
                })
        })
        && !state.unit_ignores_site_abilities(target)
}

pub(crate) fn sea_of_ash_kills(state: &GameState, unit: &Unit) -> bool {
    if unit.is_avatar
        || !matches!(unit.region, Region::Underground | Region::Underwater)
        || state.unit_ignores_site_abilities(unit)
    {
        return false;
    }
    let wrap = state.edges_connected();
    let occupied = geometry::occupied_squares(unit);
    state.sites.iter().flatten().any(|site| {
        site.card.site_static_rule() == Some(crate::sites::rules::SiteStaticRule::KillBelowNearby)
            && site_active(state, site)
            && nearby_mask(site.sq, wrap) & occupied != 0
    })
}

pub(crate) fn thin_ice_end_of_turn<const TRACE: bool>(
    state: &mut GameState,
    site: Occurrence,
    trace: &mut Vec<TraceHit>,
) {
    let Some(site) = site.find(state).filter(|site| site_active(state, site)) else {
        return;
    };
    let sq_bit = bit(site.sq);
    // Count everyone before moving anyone. Protection only excludes a minion
    // from the submerge effect, even when that minion breaks the ice.
    let mut total_power = 0i32;
    let mut affected = 0u64;
    for (index, unit) in state.units.iter().enumerate() {
        if !unit.is_avatar
            && unit.region == Region::Surface
            && geometry::occupied_squares(unit) & sq_bit != 0
        {
            total_power += i32::from(state.unit_power(unit));
            if !state.unit_ignores_site_abilities(unit) {
                affected |= 1u64 << index;
            }
        }
    }
    if total_power >= 5 {
        if TRACE {
            trace.push(TraceHit {
                card: site.card,
                controller: site.controller,
                hook_kind: HookKind::EndOfTurn,
            });
        }
        crate::movement::subsurface::submerge_selected::<TRACE>(state, site.controller, affected, trace);
    }
}

pub(crate) fn defiler_spire_end_of_turn<const TRACE: bool>(
    state: &mut GameState,
    site: Occurrence,
    active_player: PlayerId,
    trace: &mut Vec<TraceHit>,
) {
    let Some(site) = site.find(state).filter(|site| site_active(state, site)) else {
        return;
    };
    if site.controller == active_player && !state.avatar_protected_from_site(active_player) {
        if TRACE {
            trace.push(TraceHit {
                card: site.card,
                controller: active_player,
                hook_kind: HookKind::EndOfTurn,
            });
        }
        lose_avatar_life(state, active_player, 1);
    }
}

pub(crate) fn resolve_site_genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    site: Site,
    controller: PlayerId,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    match site.card.site_genesis_rule() {
        Some(crate::sites::rules::SiteGenesisRule::HealNearbyAvatars3) => {
            if TRACE {
                trace.push(TraceHit {
                    card: site.card,
                    controller,
                    hook_kind: HookKind::Genesis,
                });
            }
            let near = geometry::near_site(state, site.sq);
            for player in [0, 1] {
                if let Some(avatar) = state.avatar_of(player)
                    && geometry::locations(state, avatar).any(near)
                    && !state.avatar_protected_from_site(player)
                {
                    crate::effects::gain_avatar_life(state, player, 3);
                }
            }
            true
        }
        Some(crate::sites::rules::SiteGenesisRule::BanishDeadMinionsHeal) => {
            if TRACE {
                trace.push(TraceHit {
                    card: site.card,
                    controller,
                    hook_kind: HookKind::Genesis,
                });
            }
            let banished = state.banish_accessible_cemetery_cards(controller, |card| {
                card.def().cast_type() == CardType::Minion
            });
            if banished > 0 && !state.avatar_protected_from_site(controller) {
                let amount = i16::try_from(banished).unwrap_or(i16::MAX);
                crate::effects::gain_avatar_life(state, controller, amount);
            }
            true
        }
        Some(crate::sites::rules::SiteGenesisRule::BanishCemeteriesIfThreeDeadMinions) => {
            if TRACE {
                trace.push(TraceHit {
                    card: site.card,
                    controller,
                    hook_kind: HookKind::Genesis,
                });
            }
            // Counting a card does not affect it. Protection applies to the transfer.
            let enough = state.players.iter().flat_map(|p| &p.cemetery)
                .filter(|c| c.def().cast_type() == CardType::Minion)
                .nth(2).is_some();
            if enough {
                state.banish_accessible_cemetery_cards(controller, |_| true);
            }
            true
        }
        None => false,
    }
}

pub(crate) fn apply_cursed_iron_damage<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    aura: Aura,
    bearer_id: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let controller = forms::aura_controller(state, &aura);
    if TRACE {
        trace.push(TraceHit {
            card: aura.card,
            controller,
            hook_kind: HookKind::EndOfTurn,
        });
    }
    let damage = match aura.card.site_aura_static_rule() {
        Some(SiteAuraStaticRule::PreventArtifactDropAndDamageBearer { damage }) => damage,
        _ => return,
    };
    use crate::damage::scripted::{self, Return};
    scripted::start_card::<TRACE, R>(state, aura.card, [(bearer_id, damage)], Return::Caller, registry, trace);
}
