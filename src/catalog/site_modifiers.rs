//! Implementations for Sites and Auras.
use crate::game::ActionError;
use crate::engine::Activation;
use crate::engine::SiteTarget;
use crate::cards::{CardId, CardType, Element, Keywords, Thresholds};
use crate::catalog::sites_auras::site_active;
use crate::ecs::geometry;
use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, dispel_aura, remove_artifact_at};
use crate::effects::{
    EffectCtx, HookKind, ScriptRegistry, TraceHit, destroy_site, destroy_sites, leave_rubble,
    take_site_as_rubble,
};
use crate::engine::Action;
use crate::generated_cards::{
    BEAST_MINION_TYPE, MORTAL_MINION_TYPE, SPIRIT_MINION_TYPE, UNDEAD_MINION_TYPE,
};
use crate::generated_rule_permissions::TerrainRule;
use crate::grid::{GRID_H, Region, adjacent_mask, bit, nearby_mask, xy_of};
use crate::sites::rules::NearbySiteEffect;
use crate::state::{Aura, GameState, PlayerId, Site, Unit};
use crate::turn::end::AuraFollowUp;

fn no_affinity(gained: &[Thresholds; 2]) -> bool {
    *gained == [Thresholds::default(); 2]
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct SiteModifiers {
    areas: Vec<AreaGrant>,
    temporary_deaths_door: [bool; 2],
    max_cast_power: [Option<u8>; 2],
    /// The minions that entered each Dark Alley first, by square, until 1 of them gains its Stealth.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub dark_alley_first: Vec<(u8, u16)>,
    /// The last minion that a site had cast there with Stealth.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub stealthed_cast: Option<u16>,
    pub spells_drawn_this_turn: [u16; 2],
    /// Affinity a player gained for the turn. It isn't on any site (FAQ, Annual Fair).
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "no_affinity"))]
    pub gained_affinity: [Thresholds; 2],
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub aura_visited: Vec<(u16, u32)>,
}

impl SiteModifiers {
    pub(crate) const EMPTY: Self = Self {
        areas: Vec::new(),
        temporary_deaths_door: [false; 2],
        max_cast_power: [None; 2],
        dark_alley_first: Vec::new(),
        stealthed_cast: None,
        spells_drawn_this_turn: [0; 2],
        gained_affinity: [Thresholds { air: 0, earth: 0, fire: 0, water: 0 }; 2],
        aura_visited: Vec::new(),
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
enum AreaEffect {
    #[cfg_attr(feature = "serde", serde(rename = "UntilNextTurn"))]
    Nearby(NearbySiteEffect),
    /// The amount, and the regions of the site that grants it.
    DamageThisTurn(u8, [Region; 2]),
    AtopUntilNextTurn(crate::ecs::site_genesis::Occurrence, u32),
}

/// Capture the footprint and casting player at Genesis. Moving or replacing
/// the site later does not move the effect or transfer its expiry.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct AreaGrant {
    source: CardId,
    entered_at: u32,
    controller: PlayerId,
    squares: u32,
    effect: AreaEffect,
}

impl SiteModifiers {
    pub(crate) fn grant_atop(&mut self, source: Site, controller: PlayerId, target: crate::ecs::site_genesis::Occurrence, keywords: u32) {
        self.grant(source, controller, 0, AreaEffect::AtopUntilNextTurn(target, keywords));
    }

    fn grant(&mut self, site: Site, controller: PlayerId, squares: u32, effect: AreaEffect) {
        self.areas.push(AreaGrant {
            source: site.card,
            entered_at: site.entered_at,
            controller,
            squares,
            effect,
        });
    }

    pub(crate) fn area_mask(&self, effect: NearbySiteEffect) -> u32 {
        self.areas.iter()
            .filter(|g| g.effect == AreaEffect::Nearby(effect))
            .fold(0, |mask, g| mask | g.squares)
    }

    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.areas.is_empty()
            && self.temporary_deaths_door == [false, false]
            && self.max_cast_power == [None; 2]
            && self.dark_alley_first.is_empty()
            && self.spells_drawn_this_turn == [0, 0]
            && no_affinity(&self.gained_affinity)
            && self.aura_visited.is_empty()
    }

    pub(crate) fn expire_end(&mut self) {
        self.areas.retain(|g| matches!(g.effect, AreaEffect::Nearby(_) | AreaEffect::AtopUntilNextTurn(..)));
        self.max_cast_power = [None; 2];
        self.gained_affinity = Default::default();
    }

    pub(crate) fn turn_over(&mut self) {
        self.dark_alley_first.clear();
        self.spells_drawn_this_turn = [0, 0];
    }

    pub(crate) fn expire_start(&mut self, player: PlayerId) -> bool {
        let p = usize::from(player);
        self.areas.retain(|g| {
            g.controller != player || !matches!(g.effect, AreaEffect::Nearby(_) | AreaEffect::AtopUntilNextTurn(..))
        });
        std::mem::take(&mut self.temporary_deaths_door[p])
    }
}

fn in_back_row(sq: u8, player: PlayerId) -> bool {
    let (_, row) = xy_of(sq);
    if player == 0 {
        row == 0
    } else {
        row == GRID_H - 1
    }
}

fn active_aura_at(state: &GameState, sq: u8, rule: TerrainRule) -> bool {
    state.auras.iter().any(|a| {
        a.card.terrain_rule() == Some(rule)
            && a.sq_mask & bit(sq) != 0
            && !crate::ecs::forms::aura_abilities_suppressed(state, a)
    })
}
fn tap_income(state: &GameState, player: PlayerId, u: &Unit) -> Option<u8> {
    if u.is_avatar || u.controller != player || !state.can_pay_tap_cost(u) {
        return None;
    }
    state.auras.iter().find_map(|aura| match aura.card.terrain_rule() {
        Some(TerrainRule::TapForMana(amount))
            if geometry::shares_aura_location(state, u, aura.sq_mask)
                && !crate::ecs::forms::aura_abilities_suppressed(state, aura) => Some(amount),
        _ => None,
    })
}
fn unit_on_active_site(state: &GameState, unit: &Unit, rule: TerrainRule) -> bool {
    geometry::locations(state, unit).any(|at| {
        at.region != Region::Void
            && state.sites[usize::from(at.sq)].is_some_and(|site| {
                site.card.terrain_rule() == Some(rule) && site_active(state, &site)
            })
    }) && !state.unit_ignores_site_abilities(unit)
}

/// The same crossing grants Voidwalk during route selection and resolution.
/// A grant already obtained on this route lasts through consecutive voids.
pub(crate) fn gate_voidwalk_at(
    state: &GameState, before: &Unit, to: crate::grid::Loc, retained: bool,
) -> bool {
    !before.is_avatar && (to.region == Region::Void || geometry::is_void_site(state, to.sq))
        && (retained || (before.region != Region::Void
            && unit_on_active_site(state, before, TerrainRule::GrantVoidTraversal)))
}

/// Whether some Planar Gate lets minions into the void.
pub(crate) fn void_gate(state: &GameState) -> bool {
    active_site_in_realm(state, TerrainRule::GrantVoidTraversal)
}

fn active_site_in_realm(state: &GameState, source: TerrainRule) -> bool {
    state
        .sites
        .iter()
        .flatten()
        .any(|site| site.card.terrain_rule() == Some(source) && site_active(state, site))
}

// ---------------------------------------------------------------------------
// Mana, Thresholds, and Continuous Layer Rules
// ---------------------------------------------------------------------------

pub(crate) fn site_extra_mana(
    state: &GameState,
    site: &Site,
    player: PlayerId,
    silenced: bool,
) -> u16 {
    if silenced || site.controller != player {
        return 0;
    }
    match site.card.site_modifier() {
        Some(crate::sites::rules::SiteModifier::ThresholdBonusMana { element, bonus, .. }) => {
            let th = state.thresholds_of(player);
            let count = match element {
                Element::Air => th.air,
                Element::Earth => th.earth,
                Element::Fire => th.fire,
                Element::Water => th.water,
            };
            if count >= 1 { u16::from(bonus) } else { 0 }
        }
        _ => 0,
    }
}

pub(crate) fn doubles_income(state: &GameState, site: &Site) -> bool {
    !crate::sites::rules::site_is_fixed(state, site)
        && active_aura_at(state, site.sq, TerrainRule::PlayAtlasTopAndDoubleIncome)
}

/// Sow the Earth also doubles mana produced by the site's abilities.
pub(crate) fn gain_site_mana(state: &mut GameState, site: &Site, player: PlayerId, amount: u8) {
    state.gain_mana(player, amount);
    if doubles_income(state, site) {
        state.gain_mana(player, amount);
    }
}

pub(crate) fn leadworks_silence_mask(state: &GameState) -> u32 {
    state.site_modifiers.area_mask(NearbySiteEffect::SilenceSites)
}

pub(crate) fn bower_of_bliss_active(state: &GameState) -> bool {
    state.sites.iter().flatten().any(|site| {
        site.card.terrain_rule() == Some(TerrainRule::SilenceMortalsAsBeasts)
            && site.ordered_bower.unwrap_or_else(|| site_active(state, site))
    })
}

pub(crate) fn unit_silenced_by_site(state: &GameState, unit: &Unit) -> bool {
    if unit.is_avatar {
        return false;
    }
    let silent_hills =
        state.site_modifiers.area_mask(NearbySiteEffect::SilenceMinionsAtop);
    let affected = (silent_hills != 0 && geometry::sites_atop(state, unit) & silent_hills != 0)
        || (bower_of_bliss_active(state) && unit.minion_types() & MORTAL_MINION_TYPE != 0);
    affected && !state.unit_ignores_site_abilities(unit)
}

pub(crate) fn unit_disabled_by_site(state: &GameState, unit: &Unit) -> bool {
    if unit.is_avatar {
        return false;
    }
    let brook =
        state.site_modifiers.area_mask(NearbySiteEffect::DisableMinionsAtop);
    brook != 0 && geometry::sites_atop(state, unit) & brook != 0
}

pub(crate) fn hellmouth_area(state: &GameState, site: &Site) -> u32 {
    if site.card.site_modifier() == Some(crate::sites::rules::SiteModifier::NearbyEvilBurrowing)
        && site_active(state, site)
    {
        nearby_mask(site.sq, state.edges_connected())
    } else {
        0
    }
}

pub(crate) fn site_granted_keywords(
    state: &GameState,
    unit: &Unit,
    hellmouth: Option<u32>,
) -> Keywords {
    let mut kw = Keywords::default();
    let occupied = geometry::occupied_sites(state, unit);
    for grant in &state.site_modifiers.areas {
        if let AreaEffect::AtopUntilNextTurn(target, keywords) = grant.effect
            && target.find(state).is_some_and(|site| geometry::sites_atop(state, unit) & bit(site.sq) != 0)
        {
            kw.0 |= keywords;
        }
    }
    let quagmire = state.site_modifiers.area_mask(NearbySiteEffect::ImmobileUnits);
    if occupied & quagmire != 0 {
        kw.0 |= Keywords::IMMOBILE;
    }
    if kw.0 != 0 && state.unit_ignores_site_abilities(unit) {
        return Keywords::default();
    }
    if unit.is_avatar {
        return kw;
    }
    if unit_on_active_site(state, unit, TerrainRule::GrantVoidTraversal) {
        kw.0 |= Keywords::VOIDWALK;
    }
    // Burrowing means nothing in the void, or to a unit that is wholly under water.
    let near_hellmouth = (unit.footprint.is_some() || unit.region != Region::Underwater) && match hellmouth {
        Some(area) => area & occupied != 0,
        None => state
            .sites
            .iter()
            .flatten()
            .any(|site| hellmouth_area(state, site) & occupied != 0),
    };
    if near_hellmouth && state.treats_as_evil(unit, unit.controller)
        && !state.unit_ignores_site_abilities(unit)
    {
        kw.0 |= Keywords::BURROWING;
    }
    kw
}

// ---------------------------------------------------------------------------
// Site Genesis
// ---------------------------------------------------------------------------

pub(crate) fn resolve_site_genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    site: Site,
    controller: PlayerId,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let wrap = state.edges_connected();
    let record = |trace: &mut Vec<TraceHit>| {
        if TRACE {
            trace.push(TraceHit {
                card: site.card,
                controller,
                hook_kind: HookKind::Genesis,
            });
        }
    };
    match site.card.site_modifier_genesis() {
        // Targeted grants use the site Genesis announcement and ward window.
        Some(crate::sites::rules::SiteModifierGenesis::GrantAtopNearbyTargetUntilNextTurn { .. }) => false,
        Some(crate::sites::rules::SiteModifierGenesis::GainMana { amount }) => {
            record(trace);
            gain_site_mana(state, &site, controller, amount);
            true
        }
        Some(crate::sites::rules::SiteModifierGenesis::GainManaIfUniqueControlled { amount }) => {
            record(trace);
            let count = state
                .sites
                .iter()
                .flatten()
                .filter(|other| {
                    !other.is_rubble && other.controller == controller && other.card == site.card
                })
                .count();
            if count == 1 {
                gain_site_mana(state, &site, controller, amount);
            }
            true
        }
        Some(crate::sites::rules::SiteModifierGenesis::GainManaPerNearbyEnemySite { amount }) => {
            record(trace);
            let near = nearby_mask(site.sq, wrap);
            let mut count = 0u8;
            let mut mask = near;
            while mask != 0 {
                let sq = mask.trailing_zeros() as u8;
                mask &= mask - 1;
                if state.sites[usize::from(sq)].is_some()
                    && state.units.iter().any(|u| {
                        u.controller != controller
                            && geometry::sites_atop(state, u) & bit(sq) != 0
                    })
                {
                    count = count.saturating_add(amount);
                }
            }
            gain_site_mana(state, &site, controller, count);
            true
        }
        Some(crate::sites::rules::SiteModifierGenesis::SummonHere {
            token,
            count,
            water_threshold,
            submerged,
        }) => {
            if state.thresholds_of(controller).water < water_threshold {
                return true;
            }
            record(trace);
            let region = if submerged {
                Region::Underwater
            } else {
                Region::Surface
            };
            for _ in 0..count {
                let _ = crate::effects::summon_token(
                    state,
                    token,
                    controller,
                    site.sq,
                    region,
                );
            }
            true
        }
        Some(crate::sites::rules::SiteModifierGenesis::MarkNearbyUntilNextTurn { effect }) => {
            record(trace);
            let near = nearby_mask(site.sq, wrap);
            let reactions = if effect == NearbySiteEffect::SilenceSites {
                crate::sites::rules::silence_reactions(state, controller, near)
            } else {
                Default::default()
            };
            state.site_modifiers.grant(site, controller, near, AreaEffect::Nearby(effect));
            crate::sites::rules::resolve_vindictive::<TRACE>(
                state, controller, &reactions, 1, HookKind::SiteModified, trace,
            );
            true
        }
        Some(crate::sites::rules::SiteModifierGenesis::MarkNearbyDamageBonusThisTurn { bonus }) => {
            record(trace);
            let regions = geometry::site_regions(state, site.sq);
            state.site_modifiers.grant(
                site, controller, nearby_mask(site.sq, wrap), AreaEffect::DamageThisTurn(bonus, regions),
            );
            true
        }
        Some(crate::sites::rules::SiteModifierGenesis::AllowLowPowerCastAnySiteThisTurn {
            max_power,
        }) => {
            record(trace);
            let pid = usize::from(controller);
            let limit = &mut state.site_modifiers.max_cast_power[pid];
            *limit = Some(max_power.max(limit.unwrap_or_default()));
            true
        }
        Some(crate::sites::rules::SiteModifierGenesis::EnterDeathsDoorAndSummonDead) => {
            record(trace);
            state.site_modifiers.temporary_deaths_door[usize::from(controller)] = true;
            crate::effects::enter_deaths_door(state, controller);
            true
        }
        None => false,
    }
}

// ---------------------------------------------------------------------------
// Damage, Site Damage, and Destruction
// ---------------------------------------------------------------------------

pub(crate) struct DamageIncrease {
    pub(crate) card: CardId,
    pub(crate) entered_at: u32,
    pub(crate) controller: PlayerId,
    pub(crate) amount: i16,
}

/// Each site's effect increases damage to the unit on its own.
pub(crate) fn damage_increases(state: &GameState, unit: &Unit) -> impl Iterator<Item = DamageIncrease> {
    let ignored = !state.site_modifiers.areas.is_empty() && state.unit_ignores_site_abilities(unit);
    state.site_modifiers.areas.iter().filter_map(move |grant| match grant.effect {
        AreaEffect::DamageThisTurn(amount, regions) if !ignored && geometry::locations(state, unit)
            .any(|at| grant.squares & bit(at.sq) != 0 && regions.contains(&at.region)) => Some(DamageIncrease {
            card: grant.source,
            entered_at: grant.entered_at,
            controller: grant.controller,
            amount: i16::from(amount),
        }),
        _ => None,
    })
}

pub(crate) fn damage_increase_count(state: &GameState) -> usize {
    state.site_modifiers.areas.iter()
        .filter(|grant| matches!(grant.effect, AreaEffect::DamageThisTurn(..)))
        .count()
}

/// The Mortal Soils that protect this site, the other player's first: they act in turn.
fn mortal_soils(state: &GameState, sq: u8) -> smallvec::SmallVec<[(PlayerId, u16, CardId); 2]> {
    let mut soils: smallvec::SmallVec<[_; 2]> = state.auras.iter().filter(|aura| {
        aura.card.terrain_rule() == Some(TerrainRule::BanishDeadMinionToPreventSiteDamage)
            && aura.sq_mask & bit(sq) != 0
            && !crate::ecs::forms::aura_abilities_suppressed(state, aura)
    }).map(|aura| (crate::ecs::forms::aura_controller(state, aura), aura.id, aura.card)).collect();
    soils.sort_unstable_by_key(|&(controller, id, _)| (controller == state.active_player, id));
    soils
}

/// Its controller won't banish a minion: the aura is dispelled and the site takes the damage.
pub(crate) fn dispel_mortal_soil(
    state: &mut GameState, sq: u8, amount: i16, damage: &EffectCtx, kind: crate::effects::SiteDamage,
) {
    if let Some(&(_, id, _)) = mortal_soils(state, sq).first() {
        crate::turn::aura::remove(state, id);
    }
    crate::effects::damage_site_from(state, sq, amount, damage, kind);
}

/// Returns `true` if `Mortal Soil` prevented the site damage.
pub(crate) fn on_site_damaged(
    state: &mut GameState, sq: u8, amount: i16, damage: &EffectCtx, kind: crate::effects::SiteDamage,
) -> bool {
    for (controller, id, source) in mortal_soils(state, sq) {
        if crate::catalog::site_triggers::prevent_with_dead_minion(state, source, controller, sq, amount, damage, kind) {
            return true;
        }
        crate::turn::aura::remove(state, id);
    }

    if state.sites[usize::from(sq)].is_some_and(|site| {
        matches!(
            site.card.site_modifier(),
            Some(crate::sites::rules::SiteModifier::ThresholdBonusMana {
                element,
                drawback: crate::sites::rules::SiteDrawback::DestroyWhenDamaged,
                ..
            }) if state.thresholds_of(site.controller).requires(element)
        ) && site_active(state, &site)
    }) {
        let mut trace = Vec::new();
        destroy_site::<false>(state, sq, damage.controller, &mut trace);
    }
    false
}

/// Roots of Yggdrasil, or a copy of them, with their ability. Ask before the site leaves.
pub(crate) fn destroys_everything(state: &GameState, site: &Site) -> bool {
    site.card.site_modifier() == Some(crate::sites::rules::SiteModifier::DestroyAllOnDeath) && site_active(state, site)
}

pub(crate) fn destroy_everything<const TRACE: bool>(
    state: &mut GameState, acting_player: PlayerId, trace: &mut Vec<TraceHit>,
) {
    state.begin_destruction();
    for index in 0..state.units.len() {
        let unit = &state.units[index];
        if !unit.is_avatar && !state.unit_ignores_site_abilities(unit) {
            // This follows whatever destroyed the Roots. A minion that was destroyed along with them
            // has already spent its Ward on that.
            if unit.is_marked_for_destruction() {
                crate::effects::consume_ward(&mut state.units[index]);
            }
            state.units[index].request_destruction();
        }
    }
    destroy_sites::<TRACE>(state, crate::grid::ALL_SQUARES_MASK, acting_player, trace);
    for idx in (0..state.artifacts.len()).rev() {
        let _ = remove_artifact_at(
            state,
            idx,
            ArtifactDestination::Cemetery,
            ArtifactOrder::KeepOrder,
        );
    }
    for idx in (0..state.auras.len()).rev() {
        let _ = dispel_aura(state, idx);
    }
    for flipped in std::mem::take(&mut state.flipped_cards) {
        state.put_in_cemetery(flipped.owner, flipped.card);
    }
}

// ---------------------------------------------------------------------------
// Minion Casting, Entry, and Site/Aura Triggers
// ---------------------------------------------------------------------------

pub(crate) fn grants_stealthed_cast(state: &GameState, site: &Site, player: PlayerId) -> bool {
    if site.controller == player || site.is_rubble {
        return false;
    }
    let Some(crate::sites::rules::SiteModifier::ThresholdBonusMana {
        element,
        drawback: crate::sites::rules::SiteDrawback::OpponentMayCastStealthedHere,
        ..
    }) = site.card.site_modifier() else {
        return false;
    };
    site_active(state, site) && state.thresholds_of(site.controller).requires(element)
}

/// Whether `player` can cast a minion with this power to any site this turn.
pub(crate) fn casts_to_any_site(state: &GameState, player: PlayerId, power: i16) -> bool {
    state.site_modifiers.max_cast_power[usize::from(player)].is_some_and(|limit| power <= i16::from(limit))
}

/// Evil Presence: the sites that `player` may summon Spirits to.
pub(crate) fn spirit_cast_sites(state: &GameState, player: PlayerId) -> u32 {
    let mut mask = 0;
    for aura in &state.auras {
        if aura.card.terrain_rule() == Some(TerrainRule::SummonSpiritWithChargeAndReturn)
            && !crate::ecs::forms::aura_abilities_suppressed(state, aura)
            && crate::ecs::forms::aura_controller(state, aura) == player
        {
            let mut m = aura.sq_mask;
            while m != 0 {
                let sq = m.trailing_zeros() as usize;
                m &= m - 1;
                if state.sites[sq].is_some() {
                    mask |= bit(sq as u8);
                }
            }
        }
    }
    mask
}

pub(crate) fn site_cast_locations(state: &GameState, player: PlayerId, card: CardId) -> u32 {
    if card.def().cast_type() != CardType::Minion {
        return 0;
    }
    let mut mask = 0u32;
    let spore = casts_to_any_site(state, player, i16::from(card.def().attack.unwrap_or(0)));
    let is_spirit = crate::generated_cards::MINION_TYPES[card.0 as usize] & SPIRIT_MINION_TYPE != 0;

    for site in state.sites.iter().flatten() {
        if site.is_rubble {
            continue;
        }
        if spore {
            mask |= bit(site.sq);
        }
        if grants_stealthed_cast(state, site, player) {
            mask |= bit(site.sq);
        }
    }
    if is_spirit {
        mask |= spirit_cast_sites(state, player);
    }
    mask
}

fn hides_first_entrant(state: &GameState, unit: &Unit, sq: u8) -> bool {
    !unit.is_avatar
        && !state.unit_ignores_site_abilities(unit)
        && state.sites[usize::from(sq)].is_some_and(|site| {
            !site.first_entry_spent
                && site_active(state, &site)
                && matches!(site.card.site_modifier(), Some(crate::sites::rules::SiteModifier::FirstEntryStealth))
        })
}

/// Dark Alley and Old Mortimer's Den act on a minion that enters them.
pub(crate) fn acts_on_entry(state: &GameState, site: Site, unit: &Unit) -> bool {
    use crate::sites::rules::SiteModifier::{FirstEntryStealth, KillEntryAndBounceAsRubble};
    !unit.is_avatar && match site.card.site_modifier() {
        Some(FirstEntryStealth) => !site.first_entry_spent
            || state.site_modifiers.dark_alley_first.contains(&(site.sq, unit.id)),
        Some(KillEntryAndBounceAsRubble) => true,
        _ => false,
    }
}

/// Old Mortimer's Den goes back to hand, leaving Rubble behind. It isn't destroyed.
fn return_as_rubble(state: &mut GameState, site: Site) {
    let (card, owner) = leave_rubble(state, &site);
    state.players[usize::from(owner)].hand.push(card);
}

/// Old Mortimer's Den still returns when its entrant died before it could act.
pub(crate) fn act_without_entrant(state: &mut GameState, site: Site) {
    if site_active(state, &site)
        && matches!(site.card.site_modifier(), Some(crate::sites::rules::SiteModifier::KillEntryAndBounceAsRubble))
    {
        return_as_rubble(state, site);
    }
}

/// Dark Alley: remember who came to these squares first, before an event on the way brings anyone else.
/// Minions that enter together are all first. The Alley's controller orders its ability, and it acts once.
pub(crate) fn note_first_entrants(state: &mut GameState, entrants: impl IntoIterator<Item = (u16, u32)>) {
    let mut first = Vec::new();
    for (id, squares) in entrants {
        let Some(index) = state.unit_index(id) else { continue };
        let unit = &state.units[index];
        for sq in crate::ecs::geometry::squares(squares) {
            if hides_first_entrant(state, unit, sq)
                && !state.site_modifiers.dark_alley_first.iter().any(|&(at, _)| at == sq)
            {
                first.push((sq, id));
            }
        }
    }
    // The first entry spends the ability even when a later trigger kills the
    // entrant. Silencing the site during Genesis cannot cancel this trigger.
    for &(sq, _) in &first {
        state.sites[usize::from(sq)].as_mut().unwrap().first_entry_spent = true;
    }
    state.site_modifiers.dark_alley_first.extend(first);
}

/// Give a Dark Alley's Stealth to `unit_id`, unless another minion entered it first.
pub(crate) fn hide_first_entrant(state: &mut GameState, unit_id: u16, sq: u8) -> bool {
    let Some(index) = state.unit_index(unit_id) else { return false };
    let first = &state.site_modifiers.dark_alley_first;
    if !first.contains(&(sq, unit_id)) && !hides_first_entrant(state, &state.units[index], sq)
    {
        return false;
    }
    state.sites[usize::from(sq)].as_mut().unwrap().first_entry_spent = true;
    state.site_modifiers.dark_alley_first.retain(|&(at, _)| at != sq);
    // Codex, Disabled: a disabled minion loses Stealth. It still was the first to enter.
    if state.units[index].is_disabled() {
        return false;
    }
    state.units[index].stealth = true;
    true
}

/// A triggered aura is its own source. Its ability can still return the
/// card after a different trigger removes the entrant or its site.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct EntryAura {
    pub(crate) player: PlayerId,
    unit_id: u16,
    aura_id: u16,
    effect: EntryEffect,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
enum EntryEffect {
    Charge,
    Submerge,
}

/// An affected water site can be entered from above or below. A Spirit
/// summon instead checks the aura's locations, including the void.
pub(crate) fn entry_auras<'a>(
    state: &'a GameState,
    unit: &'a Unit,
    entered: u32,
    summoned: bool,
) -> impl Iterator<Item = EntryAura> + 'a {
    let mut water = None;
    state.auras.iter().filter_map(move |aura| {
        if unit.is_avatar || aura.sq_mask & entered == 0 {
            return None;
        }
        let effect = match aura.card.terrain_rule()? {
            TerrainRule::SubmergeOnWaterEntryAndReturn
                if aura.sq_mask & entered & *water.get_or_insert_with(|| state.terrain_masks().water) != 0 =>
                EntryEffect::Submerge,
            TerrainRule::SummonSpiritWithChargeAndReturn
                if summoned && state.belongs_to(unit, SPIRIT_MINION_TYPE)
                    && geometry::shares_aura_location(state, unit, aura.sq_mask) =>
                EntryEffect::Charge,
            _ => return None,
        };
        let player = crate::ecs::forms::aura_controller(state, aura);
        if crate::ecs::forms::aura_abilities_suppressed(state, aura)
            || (matches!(effect, EntryEffect::Charge) && player != unit.controller)
        {
            return None;
        }
        Some(EntryAura { player, unit_id: unit.id, aura_id: aura.id, effect })
    })
}

pub(crate) fn aura_affects(state: &GameState, unit: &Unit, card: CardId) -> bool {
    !state.unit_protected_from_non_unit(unit) && !unit.protected_from_card(state, card)
}

impl EntryAura {
    pub(crate) fn action(self) -> Action {
        Action::OrderSummonAura { unit_id: self.unit_id, aura_id: self.aura_id }
    }

    /// Whether the aura gives the entrant Charge and does nothing else.
    pub(crate) fn only_charges(self) -> bool {
        matches!(self.effect, EntryEffect::Charge)
    }

    pub(crate) fn resolve(self, state: &mut GameState) {
        let Some(slot) = state.auras.iter().position(|aura| aura.id == self.aura_id) else { return };
        let affected = state.live_unit(self.unit_id)
            .is_some_and(|unit| aura_affects(state, &unit, state.auras[slot].card));
        // An animated aura can be what entered. It returns only if it lives (FAQ eXfZjLHocReFQIApZdOnpM, Mariner's Curse).
        if affected && self.unit_id == self.aura_id && matches!(self.effect, EntryEffect::Submerge) {
            crate::movement::subsurface::submerge_on_entry(state, self.player, self.unit_id);
            if crate::resolution::death::survives(state, self.unit_id) {
                crate::ecs::lifecycle::return_aura_to_hand(state, slot);
            }
            return;
        }
        crate::ecs::lifecycle::return_aura_to_hand(state, slot);
        if !affected {
            return;
        }
        match self.effect {
            EntryEffect::Charge => {
                if let Some(index) = state.unit_index(self.unit_id) {
                    state.units[index].extra_keywords.0 |= Keywords::CHARGE;
                }
            }
            EntryEffect::Submerge => {
                crate::movement::subsurface::submerge_on_entry(state, self.player, self.unit_id);
            }
        }
    }
}

pub(crate) fn on_minion_entered_site(
    state: &mut GameState,
    unit_id: u16,
    sq: u8,
    acting: crate::movement::Acting,
) -> bool {
    let Some(u_idx) = state.unit_index(unit_id) else {
        return false;
    };
    if state.units[u_idx].is_avatar {
        return false;
    }
    let mut changed = false;

    if acting != crate::movement::Acting::Watchers
        && let Some(site) = state.sites[usize::from(sq)]
        && !state.unit_ignores_site_abilities(&state.units[u_idx])
    {
        match site.card.site_modifier() {
            Some(crate::sites::rules::SiteModifier::FirstEntryStealth) => {
                changed |= hide_first_entrant(state, unit_id, sq);
            }
            Some(crate::sites::rules::SiteModifier::KillEntryAndBounceAsRubble) if site_active(state, &site) => {
                state.units[u_idx].request_destruction();
                return_as_rubble(state, site);
                return true;
            }
            _ => {}
        }
    }

    if acting == crate::movement::Acting::Site {
        return changed;
    }
    // Rest in Peace: Whenever a Spirit or Undead minion occupies affected land sites, burrow it.
    // A minion that arrives together with this one enters first.
    let entered = state.units[u_idx].id;
    rest_in_peace_burrow(state, |unit| unit.id == entered);
    changed
}

fn rests_in_peace(state: &GameState, aura: &Aura, unit: &Unit, atop: u32) -> bool {
    aura.card.terrain_rule() == Some(TerrainRule::BurrowSpiritOrUndeadOnLand)
        && atop & aura.sq_mask & state.terrain_masks().land != 0
        && state.belongs_to(unit, SPIRIT_MINION_TYPE | UNDEAD_MINION_TYPE)
        && aura_affects(state, unit, aura.card)
}

/// Whether Rest in Peace would bury this unit atop one of these squares.
pub(crate) fn buries(state: &GameState, unit: &Unit, atop: u32) -> bool {
    state.auras.iter().any(|aura| {
        rests_in_peace(state, aura, unit, atop) && !crate::ecs::forms::aura_abilities_suppressed(state, aura)
    })
}

/// Whether it burrowed anything.
pub(crate) fn rest_in_peace_burrow(state: &mut GameState, minions: impl Fn(&Unit) -> bool) -> bool {
    let mut burrowed = false;
    for index in 0..state.auras.len() {
        let aura = state.auras[index];
        if aura.card.terrain_rule() != Some(TerrainRule::BurrowSpiritOrUndeadOnLand)
            || crate::ecs::forms::aura_abilities_suppressed(state, &aura)
        {
            continue;
        }
        let actor = crate::ecs::forms::aura_controller(state, &aura);
        for index in 0..state.units.len() {
            let unit = &state.units[index];
            if unit.region == Region::Surface && minions(unit) && rests_in_peace(state, &aura, unit, geometry::occupied_squares(unit)) {
                crate::movement::subsurface::burrow_unit(state, actor, index);
                burrowed |= state.units[index].region == Region::Underground;
            }
        }
    }
    burrowed
}

// ---------------------------------------------------------------------------
// Movement, Targeting, Draw, Cemetery, and Site-Play Guards
// ---------------------------------------------------------------------------

pub(crate) fn garden_of_eden_blocks_spell_draw(state: &GameState, player: PlayerId) -> bool {
    spell_draws_left(state, player) == 0
}

/// How many more spells Garden of Eden lets the player draw this turn.
pub(crate) fn spell_draws_left(state: &GameState, player: PlayerId) -> usize {
    let drawn = state.site_modifiers.spells_drawn_this_turn[usize::from(player)];
    state.sites.iter().flatten().filter_map(|site| match site.card.terrain_rule() {
        Some(TerrainRule::SpellDrawLimit(n)) if site_active(state, site) => Some(usize::from(u16::from(n).saturating_sub(drawn))),
        _ => None,
    }).min().unwrap_or(usize::MAX)
}

pub(crate) fn salt_the_earth_blocks_site_play(state: &GameState, sq: u8) -> bool {
    active_aura_at(state, sq, TerrainRule::DestroyAndBlockSitePlay)
}

pub(crate) fn varmint_warrens_protects(
    state: &GameState,
    target: &Unit,
    source_player: PlayerId,
) -> bool {
    !target.is_avatar
        && target.controller != source_player
        && state.belongs_to(target, BEAST_MINION_TYPE)
        && unit_on_active_site(state, target, TerrainRule::ShieldBeastsFromEnemyTargets)
}

/// Sites restrict transitions at their locations, not travel within one region.
pub(crate) fn blocked_water_transitions(state: &GameState, unit: &Unit) -> u32 {
    if unit.is_avatar {
        return 0;
    }
    let affected = state.sites.iter().flatten()
        .filter(|site| site.card.site_modifier()
            == Some(crate::sites::rules::SiteModifier::BlockNearbySubmergeToggle)
            && site_active(state, site))
        .fold(0, |mask, site| mask | nearby_mask(site.sq, state.edges_connected()));
    if affected != 0 && state.unit_ignores_site_abilities(unit) { 0 } else { affected }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuraEndTiming {
    ControllerTurn,
    EveryTurn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuraEndEffect {
    KillWeakest,
    KillStrongest,
    DamageThenMove(AuraDamage, AuraMove),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuraDamage {
    UnitsHere(i16),
    SurfaceMinions { here: i16, elsewhere: i16 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuraMove {
    WestOrDispel,
    UnvisitedAdjacentOrDispel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AuraEndTrigger {
    pub(crate) timing: AuraEndTiming,
    pub(crate) effect: AuraEndEffect,
}

pub(crate) fn single_square_aura_allowed(
    state: &GameState,
    card: CardId,
    anchor_sq: u8,
    origin: Option<crate::grid::Loc>,
) -> bool {
    use crate::cards::Rarity;
    use crate::sites::rules::SingleSitePlacement::*;
    let Some(&site) = state.sites.get(usize::from(anchor_sq)) else { return false };
    let Some(placement) = card.single_site_placement() else { return false };
    match placement {
        EliteOrUniqueSite => site.is_some_and(|s| s.has_rarity(Rarity::Elite) || s.has_rarity(Rarity::Unique)),
        OrdinaryOrExceptionalSite => site.is_some_and(|s| s.has_rarity(Rarity::Ordinary) || s.has_rarity(Rarity::Exceptional)),
        EmptyVoid => site.is_none(),
        NearbySite => site.is_some() && origin.is_some_and(|from| {
            nearby_mask(from.sq, state.edges_connected()) & bit(anchor_sq) != 0
        }),
        AnySite => site.is_some(),
    }
}

// ---------------------------------------------------------------------------
// Aura End-of-Turn Triggers
// ---------------------------------------------------------------------------

pub(crate) fn ranked_victims(state: &GameState, aura_id: u16) -> smallvec::SmallVec<[u16; 4]> {
    use crate::ecs::layers::PowerRank;
    let Some(aura) = state.auras.iter().find(|a| a.id == aura_id) else { return Default::default() };
    let rank = match aura.card.site_aura_end_trigger().map(|t| t.effect) {
        Some(AuraEndEffect::KillWeakest) => PowerRank::Weakest,
        Some(AuraEndEffect::KillStrongest) => PowerRank::Strongest,
        _ => return Default::default(),
    };
    state.ranked_minions(rank, state.units.iter().filter(|unit| {
        unit.is_alive() && geometry::locations(state, unit).any(|at| {
            at.region != Region::Void && aura.sq_mask & bit(at.sq) != 0
                && state.sites[usize::from(at.sq)].is_some()
        })
    }))
}

pub(crate) fn destroy_victim(state: &mut GameState, aura_id: u16, unit_id: u16) -> AuraFollowUp {
    let index = state.unit_index(unit_id).expect("validated aura victim");
    state.units[index].request_destruction();
    AuraFollowUp::CheckDeath { aura_id, unit_id }
}

/// Return the next instruction to run after any damage or death processing.
pub(crate) fn resolve_aura_end_of_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    aura: Aura,
    active_player: PlayerId,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Option<AuraFollowUp> {
    let controller = crate::ecs::forms::aura_controller(state, &aura);
    if crate::ecs::forms::aura_abilities_suppressed(state, &aura) {
        return None;
    }
    let trigger = aura.card.site_aura_end_trigger()?;
    if trigger.timing == AuraEndTiming::ControllerTurn && controller != active_player {
        return None;
    }
    if TRACE {
        trace.push(TraceHit {
            card: aura.card,
            controller,
            hook_kind: HookKind::EndOfTurn,
        });
    }
    match trigger.effect {
        AuraEndEffect::KillWeakest | AuraEndEffect::KillStrongest => {
            match ranked_victims(state, aura.id).as_slice() {
                [] => {
                    crate::turn::aura::remove(state, aura.id);
                    None
                }
                &[unit_id] => Some(destroy_victim(state, aura.id, unit_id)),
                _ => Some(AuraFollowUp::ChooseVictim(aura.id)),
            }
        }
        AuraEndEffect::DamageThenMove(damage, movement) => {
            let hits: Vec<_> = state
                .units
                .iter()
                .filter_map(|unit| {
                    let amount = match damage {
                        AuraDamage::UnitsHere(amount)
                            if geometry::shares_aura_location(state, unit, aura.sq_mask) => amount,
                        AuraDamage::SurfaceMinions { here, elsewhere } if !unit.is_avatar => {
                            let surface = geometry::locations(state, unit)
                                .filter(|at| at.region == Region::Surface)
                                .fold(0, |mask, at| mask | bit(at.sq));
                            if surface == 0 { return None; }
                            if surface & aura.sq_mask != 0 { here } else { elsewhere }
                        }
                        _ => return None,
                    };
                    Some((unit.id, amount))
                })
                .collect();
            if !hits.is_empty() {
                let at = geometry::aura_location(state, aura.sq_mask.trailing_zeros() as u8);
                let ctx = EffectCtx {
                    source_card: aura.card,
                    source_unit: aura.animation.map(|_| aura.id),
                    controller,
                    sq: at.sq,
                    region: at.region,
                    target_unit: None,
                    target_sq: None,
                };
                crate::damage::scripted::start_effect::<TRACE, R>(
                    state, ctx, hits, crate::damage::scripted::Return::Settlement, registry, trace,
                );
            }
            match movement {
                AuraMove::WestOrDispel => Some(AuraFollowUp::West(aura.id)),
                AuraMove::UnvisitedAdjacentOrDispel => Some(AuraFollowUp::Unvisited(aura.id, controller)),
            }
        }
    }
}

impl SiteModifiers {
    pub(crate) fn record_aura_shift(&mut self, aura: &Aura, to: u32) {
        if !matches!(
            aura.card.site_aura_end_trigger().map(|t| t.effect),
            Some(AuraEndEffect::DamageThenMove(
                _,
                AuraMove::UnvisitedAdjacentOrDispel
            ))
        ) {
            return;
        }
        let visited = aura.sq_mask | to;
        if let Some((_, mask)) = self.aura_visited.iter_mut().find(|(id, _)| *id == aura.id) {
            *mask |= visited;
        } else {
            self.aura_visited.push((aura.id, visited));
        }
    }
}

/// Adjacent locations the aura hasn't visited, whether or not it can move there.
fn unvisited(state: &GameState, id: u16) -> (u32, Region) {
    let Some(aura) = state.auras.iter().find(|a| a.id == id) else { return (0, Region::Surface) };
    let visited = state
        .site_modifiers
        .aura_visited
        .iter()
        .find(|(source, _)| *source == id)
        .map_or(0, |(_, mask)| *mask);
    let terrain = state.terrain_masks();
    let sq = aura.sq_mask.trailing_zeros() as u8;
    let region = if terrain.void & aura.sq_mask != 0 {
        Region::Void
    } else {
        Region::Surface
    };
    (adjacent_mask(sq, terrain.wrap) & terrain.locations(region) & !visited, region)
}

/// Whether the aura has been everywhere it could go from here, which dispels it.
pub(crate) fn nothing_unvisited(state: &GameState, id: u16) -> bool {
    unvisited(state, id).0 == 0
}

pub(crate) fn unvisited_steps(
    state: &GameState,
    id: u16,
) -> smallvec::SmallVec<[crate::grid::Loc; 4]> {
    let (candidates, region) = unvisited(state, id);
    if state.auras.iter().any(|aura| aura.id == id && aura.animation.is_some()) {
        return crate::turn::aura::steps(state, id)
            .into_iter()
            .filter(|at| at.region == region && candidates & bit(at.sq) != 0)
            .collect();
    }
    geometry::squares(candidates)
        .map(|sq| crate::grid::Loc { sq, region })
        .collect()
}

// ---------------------------------------------------------------------------
// Activated Site and Aura Abilities
// ---------------------------------------------------------------------------

fn check_site_activation(
    state: &GameState,
    player: PlayerId,
    site: &Site,
    act: crate::sites::rules::SiteActivation,
) -> Result<(), ActionError> {
    if act.requires_control && site.controller != player {
        return Err(ActionError::RuleViolation("site activation requires control"));
    }
    if act.once_per_turn && state.sites[usize::from(site.sq)].is_some_and(|s| s.activated_this_turn) {
        return Err(ActionError::RuleViolation("site activation already used this turn"));
    }
    let th = state.thresholds_of(player);
    if th.fire < act.fire_threshold || th.air < act.air_threshold {
        return Err(ActionError::InsufficientResources("site activation threshold not met"));
    }
    if state.available_mana(player) < u16::from(act.mana_cost) {
        return Err(ActionError::InsufficientResources("not enough mana for site activation"));
    }
    Ok(())
}

fn commit_site_activation(
    state: &mut GameState,
    player: PlayerId,
    sq: u8,
    act: crate::sites::rules::SiteActivation,
) {
    if act.mana_cost > 0 {
        let paid = state.pay_mana(player, act.mana_cost);
        debug_assert!(paid, "validated mana cost");
    }
    if act.once_per_turn {
        state.sites[usize::from(sq)].as_mut().expect("validated site").activated_this_turn = true;
    }
}

pub(crate) fn offer_aura_abilities(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    if state.auras.is_empty() {
        return;
    }
    // Homecoming: Minions here have "Tap -> Gain (1)."
    for u in &state.units {
        if tap_income(state, player, u).is_some() {
            out.push(Action::ActivateAbility { source_id: u.id, ability: Activation::TapForMana });
        }
    }
}

pub(crate) fn tap_for_income(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
) -> Result<(), ActionError> {
    let idx = state.unit_index(source_id).ok_or("missing unit")?;
    let amount = tap_income(state, player, &state.units[idx])
        .ok_or(ActionError::RuleViolation("cannot tap for mana"))?;
    state.units[idx].tapped = true;
    state.gain_mana(player, amount);
    Ok(())
}

pub(crate) fn visit_targets(
    state: &GameState, player: PlayerId, site: &Site, act: crate::sites::rules::SiteActivation,
    mut emit: impl FnMut(SiteTarget),
) -> Result<(), ActionError> {
    check_site_activation(state, player, site, act)?;
    let sq = site.sq;
    match act.effect {
        crate::sites::rules::SiteActivationEffect::AddTemporaryAffinity => {
            for element in Element::ALL {
                emit(SiteTarget::Element(element));
            }
        }
        crate::sites::rules::SiteActivationEffect::DestroyAndDamageNearby { .. } => {
            emit(SiteTarget::None);
        }
        crate::sites::rules::SiteActivationEffect::SacrificeMinionHereForMana { .. } => {
            for u in &state.units {
                if !u.is_avatar
                    && u.controller == player
                    && !state.unit_ignores_site_abilities(u)
                    && geometry::occupied_sites(state, u) & bit(sq) != 0
                {
                    emit(SiteTarget::Offering(u.id));
                }
            }
        }
        crate::sites::rules::SiteActivationEffect::DamageEnemyHereAndHeal { .. } => {
            for u in &state.units {
                if u.controller != player
                    && geometry::occupied_sites(state, u) & bit(sq) != 0
                    && !u.stealth
                    && !u.protected_from_card(state, site.card)
                    && !state.unit_ignores_site_abilities(u)
                    && !state.unit_protected_from_non_unit(u)
                    && !varmint_warrens_protects(state, u, player)
                {
                    emit(SiteTarget::Unit(u.id));
                }
            }
        }
        crate::sites::rules::SiteActivationEffect::SwapWithUnoccupiedBackRowSite => {
            if !crate::movement::site::site_can_move(state, site) {
                return Ok(());
            }
            for other in state.sites.iter().flatten() {
                if other.sq != sq
                    && in_back_row(other.sq, player)
                    && crate::catalog::sites_auras::site_is_empty(state, other.sq)
                    && crate::movement::site::site_can_move(state, other)
                    && crate::movement::site::swap_preserves_void(state, sq, other.sq)
                {
                    emit(SiteTarget::Site(other.sq));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn resolve_site_activation_with<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    site: Site,
    act: crate::sites::rules::SiteActivation,
    target: SiteTarget,
    registry: &impl ScriptRegistry,
    trace: &mut Vec<TraceHit>,
) -> Result<(), ActionError> {
    use crate::sites::rules::SiteActivationEffect::*;
    let mut legal = false;
    visit_targets(state, player, &site, act, |choice| legal |= choice == target)?;
    if !legal { return Err(ActionError::RuleViolation("illegal site target")); }
    let sq = site.sq;
    match (act.effect, target) {
        (AddTemporaryAffinity, SiteTarget::Element(element)) => {
            commit_site_activation(state, player, sq, act);
            let mut gain = Thresholds::default();
            element.add_affinity(&mut gain);
            state.site_modifiers.gained_affinity[usize::from(player)].add(gain);
        }
        (DestroyAndDamageNearby { damage }, SiteTarget::None) => {
            commit_site_activation(state, player, sq, act);
            let near = nearby_mask(sq, state.edges_connected());
            let (card, owner) = take_site_as_rubble::<TRACE>(state, sq, player, trace)
                .ok_or("missing site to sacrifice")?;
            let hits: Vec<(u16, i16)> = state
                .units
                .iter()
                .filter(|u| geometry::occupied_sites(state, u) & near != 0)
                .map(|u| (u.id, damage))
                .collect();
            let ctx = crate::effects::EffectCtx {
                source_card: site.card,
                source_unit: None,
                controller: player,
                sq,
                region: Region::Surface,
                target_unit: None,
                target_sq: None,
            };
            let after = crate::damage::scripted::Return::SiteActivation { card, owner };
            crate::damage::scripted::start_effect::<TRACE, _>(state, ctx, hits, after, registry, trace);
            return Ok(());
        }
        (SacrificeMinionHereForMana { mana }, SiteTarget::Offering(uid)) => {
            let idx = state.unit_index(uid).ok_or("missing minion")?;
            commit_site_activation(state, player, sq, act);
            state.units[idx].request_sacrifice();
            gain_site_mana(state, &site, player, mana);
        }
        (DamageEnemyHereAndHeal { damage, life }, SiteTarget::Unit(uid)) => {
            let index = state.unit_index(uid).ok_or("missing target")?;
            commit_site_activation(state, player, sq, act);
            if !crate::effects::unit_ward_blocks(&mut state.units[index], player) {
                let ctx = crate::effects::EffectCtx {
                    source_card: site.card,
                    source_unit: None,
                    controller: player,
                    sq,
                    region: Region::Surface,
                    target_unit: Some(uid),
                    target_sq: None,
                };
                let after = crate::damage::scripted::Return::HealOnDamage {
                    player, target: uid, minimum: damage, heal: life,
                };
                crate::damage::scripted::start_effect::<TRACE, _>(
                    state, ctx, [(uid, damage)], after, registry, trace,
                );
                return Ok(());
            }
        }
        (SwapWithUnoccupiedBackRowSite, SiteTarget::Site(dest)) => {
            let other = state.sites[usize::from(dest)].ok_or("target is void")?;
            commit_site_activation(state, player, sq, act);
            crate::movement::site::swap_sites::<TRACE>(state, site, other, player, trace);
        }
        _ => unreachable!("site target generated for a different effect"),
    }
    crate::engine::check_state_based_with::<TRACE, _>(state, registry, trace);
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::ecs::world::Player;
    use super::*;
    use crate::cards::card_by_name;
    use crate::engine::{DeckSpec, create_game_with_first};
    use crate::sites::rules::{SiteActivation, SiteActivationEffect};

    const ON_LAND: [Region; 2] = [Region::Surface, Region::Underground];

    fn test_state() -> GameState {
        let deck = |avatar: &str| DeckSpec {
            collection: Vec::new(),
            avatar: card_by_name(avatar).unwrap(),
            spellbook: Vec::new(),
            atlas: Vec::new(),
        };
        let mut state =
            create_game_with_first([deck("Avatar of Earth"), deck("Avatar of Air")], 11, 0);
        state.phase = crate::state::Phase::Main;
        state.active_player = 0;
        state.sites[7] = Some(Site::played(card_by_name("Valley").unwrap(), 0, 7));
        state.players[0].mana_gained = 5;
        state
    }

    #[test]
    fn first_attack_and_lone_entry_follow_the_site_then_reset() {
        use crate::catalog::site_triggers::{first_attack_blocks_defense, on_minion_entered_site};
        use crate::effects::summon_token_at;

        for name in ["Dread Thicket", "Troll Bridge"] {
            let mut state = test_state();
            let original = Site::played(card_by_name(name).unwrap(), 1, 6);
            state.sites[6] = Some(original);
            let id = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
            let trigger = |state: &mut GameState, sq| {
                if name == "Dread Thicket" {
                    state.site_triggers.stepped_out_of = Some((id, bit(sq)));
                    let attacker = state.units[state.unit_index(id).unwrap()];
                    first_attack_blocks_defense(state, &attacker)
                } else {
                    let fired = on_minion_entered_site(state, id, sq, false, Some(id));
                    state.site_triggers.prompt = None;
                    fired
                }
            };
            assert!(trigger(&mut state, 6), "{name}");
            let neighbor = state.sites[7].unwrap();
            crate::movement::site::swap_sites::<false>(
                &mut state, original, neighbor, 0, &mut Vec::new(),
            );
            assert!(!trigger(&mut state, 7), "{name}");
            state.forget_turn();
            assert!(trigger(&mut state, 7), "{name}");
            state.sites[7] = Some(Site::played(original.card, 1, 7));
            assert!(trigger(&mut state, 7), "{name}");
        }
    }

    #[test]
    fn archived_sites_recover_usage_and_only_turn_scoped_flags_expire() {
        let mut state = test_state();
        let site = |name, sq| Site::played(card_by_name(name).unwrap(), 0, sq);
        state.sites[6] = Some(site("Dark Alley", 6));
        state.sites[7] = Some(site("Cloud City", 7));
        state.sites[8] = Some(site("Troll Bridge", 8));
        state.sites[9] = Some(site("Dread Thicket", 9));
        state.sites[6].as_mut().unwrap().first_entry_spent = true;
        let turn = state.turn;
        state.sites[7].as_mut().unwrap().flight_turn = Some(turn);
        for sq in [8, 9] {
            state.sites[sq].as_mut().unwrap().triggered_this_turn = true;
        }
        crate::archive::capture(&mut state);
        state.sites[6].as_mut().unwrap().first_entry_spent = false;
        state.forget_turn();
        state.turn += 1;
        crate::archive::restore(&mut state, 0, false);
        assert_eq!(state.sites[7].unwrap().flight_turn, Some(state.turn));
        for sq in [8, 9] {
            assert!(state.sites[sq].unwrap().triggered_this_turn);
        }
        state.forget_turn();
        assert!(state.sites[6].unwrap().first_entry_spent);
        for sq in [8, 9] {
            assert!(!state.sites[sq].unwrap().triggered_this_turn);
        }
    }

    #[cfg(feature = "serde")]
    #[test]
    fn flight_turn_keeps_the_replay_field_name() {
        let mut site = Site::played(card_by_name("Cloud City").unwrap(), 0, 6);
        site.flight_turn = Some(13);
        let frame = serde_json::to_value(site).unwrap();
        assert_eq!(frame["cloud_city_flew_turn"], 13);
        assert!(frame.get("flight_turn").is_none());
        assert!(frame.get("first_entry_spent").is_none());
    }

    #[test]
    fn simultaneous_hits_reserve_one_card_each_and_refresh_payment_indices() {
        use crate::catalog::site_triggers::prevent_with_dead_minion;
        use crate::effects::{EffectCtx, SiteDamage};
        use crate::engine::{Action, CemeteryCard};

        let mut state = test_state();
        let card = |name| card_by_name(name).unwrap();
        let source = card("Mortal Soil");
        state.players[0].cemetery.extend(["Bosk Troll", "Zap!", "Foot Soldier", "Vile Imp"].map(card));
        let pick = |index| Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index }) };
        let damage = EffectCtx::from_unit(&state.units[0]);
        let mut prevent = || prevent_with_dead_minion(&mut state, source, 0, 7, 1, &damage, SiteDamage::Effect);
        for _ in 0..3 {
            assert!(prevent());
        }
        assert!(!prevent());
        assert_eq!(state.actions(Player::P0), [pick(0), pick(2), pick(3)]);
        assert_eq!(state.pending_choice_source(Player::P0, pick(2)), Some(source));
        state.apply(Player::P0, pick(0)).unwrap();
        assert_eq!(state.actions(Player::P0), [pick(1), pick(2)]);
        assert!(state.apply(Player::P0, pick(3)).is_err());
        state.apply(Player::P0, pick(2)).unwrap();
        assert_eq!(state.players[0].cemetery.as_slice(), [card("Zap!")]);
        assert_eq!(state.players[0].banished, ["Bosk Troll", "Vile Imp", "Foot Soldier"].map(card));
        assert!(!state.has_pending_response());
    }

    #[test]
    fn site_activation_validates_before_paying_or_recording_usage() {
        let mut state = test_state();
        let site = state.sites[7].unwrap();
        let act = SiteActivation {
            requires_control: true,
            once_per_turn: true,
            mana_cost: 2,
            fire_threshold: 0,
            air_threshold: 0,
            effect: SiteActivationEffect::AddTemporaryAffinity,
        };
        let mut trace = Vec::new();
        // Invalid element must neither spend mana nor mark once_per_turn.
        assert!(
            resolve_site_activation_with::<false>(
                &mut state, 0, site, act, SiteTarget::None, &*crate::RULES, &mut trace
            )
            .is_err()
        );
        assert_eq!(state.available_mana(0), 6);
        assert!(!state.sites[7].unwrap().activated_this_turn);
        // Valid activation pays mana AND records usage even for AddTemporaryAffinity.
        assert!(
            resolve_site_activation_with::<false>(
                &mut state, 0, site, act, SiteTarget::Element(Element::Air), &*crate::RULES, &mut trace
            )
            .is_ok()
        );
        assert_eq!(state.available_mana(0), 4);
        assert!(state.sites[7].unwrap().activated_this_turn);
        assert_eq!(state.site_modifiers.gained_affinity[0].air, 1);
        // Second activation rejected because once_per_turn is honoured.
        assert!(
            resolve_site_activation_with::<false>(
                &mut state, 0, site, act, SiteTarget::Element(Element::Earth), &*crate::RULES, &mut trace
            )
            .is_err()
        );
        assert_eq!(state.available_mana(0), 4);
    }

    #[test]
    fn site_activation_honours_mana_cost_control_thresholds_and_varied_amounts() {
        let mut state = test_state();
        let site = state.sites[7].unwrap();
        let enemy_id = crate::effects::summon_token(
            &mut state,
            card_by_name("Ogre Goons").unwrap(),
            1,
            7,
            Region::Surface,
        )
        .expect("spawn enemy minion");
        let index = state.unit_index(enemy_id).unwrap();
        state.units[index].power_mod = 10;
        state.players[0].mana_gained = 0;
        let act = SiteActivation {
            requires_control: true,
            once_per_turn: false,
            mana_cost: 2,
            fire_threshold: 0,
            air_threshold: 0,
            effect: SiteActivationEffect::DamageEnemyHereAndHeal { damage: 4, life: 6 },
        };
        let mut trace = Vec::new();
        // Insufficient mana rejected for non-affinity effect.
        assert!(
            resolve_site_activation_with::<false>(
                &mut state,
                0,
                site,
                act,
                SiteTarget::Unit(enemy_id),
                &*crate::RULES, &mut trace
            )
            .is_err()
        );
        // With mana, varied damage/life apply AND once_per_turn=false allows repeat.
        state.players[0].mana_gained = 3;
        state.avatar_of_mut(0).unwrap().life = 5;
        let life_before = state.avatar_of(0).unwrap().life;
        assert!(
            resolve_site_activation_with::<false>(
                &mut state,
                0,
                site,
                act,
                SiteTarget::Unit(enemy_id),
                &*crate::RULES, &mut trace
            )
            .is_ok()
        );
        assert_eq!(state.available_mana(0), 2);
        assert_eq!(state.avatar_of(0).unwrap().life, life_before + 6);
        assert_eq!(state.units[state.unit_index(enemy_id).unwrap()].damage, 4);
        assert!(!state.sites[7].unwrap().activated_this_turn);
        // Second call succeeds because once_per_turn is false.
        assert!(
            resolve_site_activation_with::<false>(
                &mut state,
                0,
                site,
                act,
                SiteTarget::Unit(enemy_id),
                &*crate::RULES, &mut trace
            )
            .is_ok()
        );
        assert_eq!(state.available_mana(0), 0);
        assert_eq!(state.avatar_of(0).unwrap().life, life_before + 12);
        // requires_control=true rejects opponent; requires_control=false allows opponent.
        state.players[1].mana_gained = 2;
        assert!(
            resolve_site_activation_with::<false>(
                &mut state,
                1,
                site,
                act,
                SiteTarget::Unit(enemy_id),
                &*crate::RULES, &mut trace
            )
            .is_err()
        );
        let shared = SiteActivation {
            requires_control: false,
            once_per_turn: true,
            mana_cost: 0,
            fire_threshold: 1,
            air_threshold: 0,
            effect: SiteActivationEffect::DestroyAndDamageNearby { damage: 2 },
        };
        // Missing fire_threshold fails without marking used or destroying site.
        assert!(
            resolve_site_activation_with::<false>(
                &mut state, 1, site, shared, SiteTarget::None, &*crate::RULES, &mut trace
            )
            .is_err()
        );
        assert!(state.sites[7].is_some());
        assert!(!state.sites[7].unwrap().activated_this_turn);
    }

    #[test]
    fn egg_varied_positive_and_negative_life_deltas() {
        let mut state = test_state();
        let artifact = crate::state::Artifact {
            id: state.alloc_id(),
            card: card_by_name("Angel's Egg").unwrap(),
            owner: 0,
            controller: 0,
            sq: 7,
            region: Region::Surface,
            carried_by: None,
            tapped: false,
            facing: 0,
        };
        state.avatar_of_mut(0).unwrap().life = 15;
        let life0 = state.avatar_of(0).unwrap().life;
        crate::artifact_life::Egg { life_delta: 3 }.resolve(&mut state, artifact);
        assert_eq!(state.avatar_of(0).unwrap().life, life0 + 3);
        crate::artifact_life::Egg { life_delta: -2 }.resolve(&mut state, artifact);
        assert_eq!(state.avatar_of(0).unwrap().life, life0 + 1);
    }

    #[test]
    fn site_modifier_genesis_exposes_damage_bonus_and_max_power() {
        let mut state = test_state();
        let unit_id = crate::effects::summon_token(
            &mut state,
            card_by_name("Ogre Goons").unwrap(),
            1,
            7,
            Region::Surface,
        )
        .expect("spawn unit");
        // Verify MarkNearbyDamageBonusThisTurn uses exposed bonus (not hardcoded 1).
        let site = Site::played(card_by_name("Valley").unwrap(), 0, 7);
        state.site_modifiers.grant(site, 0, bit(7), AreaEffect::DamageThisTurn(3, ON_LAND));
        state.site_modifiers.grant(site, 1, bit(8), AreaEffect::DamageThisTurn(5, ON_LAND));
        let increases = |state: &GameState| -> Vec<(PlayerId, i16)> {
            let unit = &state.units[state.unit_index(unit_id).unwrap()];
            damage_increases(state, unit).map(|increase| (increase.controller, increase.amount)).collect()
        };
        assert_eq!(increases(&state), [(0, 3)]);
        state.site_modifiers.grant(site, 1, bit(7), AreaEffect::DamageThisTurn(5, ON_LAND));
        assert_eq!(increases(&state), [(0, 3), (1, 5)], "each effect applies on its own");
        state.site_modifiers.expire_end();
        assert!(increases(&state).is_empty());
        // Verify AllowLowPowerCastAnySiteThisTurn uses exposed max_power (not hardcoded 2).
        state.sites[8] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 8));
        state.site_modifiers.max_cast_power[0] = Some(1);
        let p1 = card_by_name("Foot Soldier").unwrap();
        let p2 = card_by_name("Ogre Goons").unwrap();
        assert!(p1.def().attack.unwrap_or(0) <= 1);
        assert!(p2.def().attack.unwrap_or(0) > 1);
        assert_ne!(site_cast_locations(&state, 0, p1) & bit(8), 0);
        assert_eq!(site_cast_locations(&state, 0, p2) & bit(8), 0);
        state.site_modifiers.expire_end();
        assert_eq!(site_cast_locations(&state, 0, p1) & bit(8), 0);
    }

    #[test]
    fn overlapping_grants_expire_by_casting_player_and_duration() {
        let mut grants = SiteModifiers::default();
        let site = Site::played(card_by_name("Valley").unwrap(), 0, 7);
        let effect = NearbySiteEffect::SilenceSites;
        grants.grant(site, 0, bit(7) | bit(8), AreaEffect::Nearby(effect));
        grants.grant(site, 1, bit(8), AreaEffect::Nearby(effect));
        grants.grant(site, 0, bit(7), AreaEffect::DamageThisTurn(2, ON_LAND));
        grants.expire_end();
        assert!(!grants.areas.iter().any(|grant| matches!(grant.effect, AreaEffect::DamageThisTurn(..))));
        assert_eq!(grants.area_mask(effect), bit(7) | bit(8));
        grants.expire_start(0);
        assert_eq!(grants.area_mask(effect), bit(8));
        grants.expire_start(1);
        assert!(grants.is_empty());
    }
}
