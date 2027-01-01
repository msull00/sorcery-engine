//! Catalog implementations for Minions.

use crate::abilities_layer::{active_rule, has_active_rule, unsilenced_rule};
use crate::game::ActionError;
use crate::engine::SummonSource;
use crate::engine::Activation;
use crate::generated_rule_permissions::{MinionRule, SiteContact};
use crate::cards::{CardId, Keywords, Rarity};
use crate::ecs::geometry;
use crate::generated_cards::{BEAST_MINION_TYPE, GIANT_MINION_TYPE, MORTAL_MINION_TYPE};
use crate::grid::{GRID_H, GRID_W, Loc, Region, TerrainMasks, bit, sq_of, xy_of};
use crate::state::{GameState, PlayerId, Unit};

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "empty_bools"))]
    pub life_lost_this_turn: [bool; 2],
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "empty_bools"))]
    pub ally_died_this_turn: [bool; 2],
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "empty_bools"))]
    pub ally_died_last_turn: [bool; 2],
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "empty_bools"))]
    pub mortal_died_this_turn: [bool; 2],
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub gnarled_untapped_this_turn: Vec<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub castle_haunt_sites: Vec<(u16, u8)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub hollow_one_enabled: Vec<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub silencing_snow: Vec<(u8, PlayerId)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub blunderbore_banish: Vec<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub proceed_to_end_phase: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub in_end_phase: bool,
    /// Healing owed for the damage being dealt now.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub healing_after_damage: Vec<(PlayerId, i16)>,
    /// The current non-combat strike owns these batches until it lands.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub splash_after_strike: Vec<crate::damage::splash::Splash>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        life_lost_this_turn: [false; 2],
        ally_died_this_turn: [false; 2],
        ally_died_last_turn: [false; 2],
        mortal_died_this_turn: [false; 2],
        gnarled_untapped_this_turn: Vec::new(),
        castle_haunt_sites: Vec::new(),
        hollow_one_enabled: Vec::new(),
        silencing_snow: Vec::new(),
        blunderbore_banish: Vec::new(),
        proceed_to_end_phase: false,
        in_end_phase: false,
        healing_after_damage: Vec::new(),
        splash_after_strike: Vec::new(),
    };
}

#[cfg(feature = "serde")]
fn empty_bools(b: &[bool; 2]) -> bool {
    *b == [false, false]
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.life_lost_this_turn == [false, false]
            && self.ally_died_this_turn == [false, false]
            && self.ally_died_last_turn == [false, false]
            && self.mortal_died_this_turn == [false, false]
            && self.gnarled_untapped_this_turn.is_empty()
            && self.castle_haunt_sites.is_empty()
            && self.hollow_one_enabled.is_empty()
            && self.silencing_snow.is_empty()
            && self.blunderbore_banish.is_empty()
            && !self.proceed_to_end_phase
    }
}

// --- Layers (Power, Keywords, Disables, Control) ---

pub(crate) fn static_power_delta(state: &GameState, unit: &Unit) -> i16 {
    let controller = unit.before_conditional_control();
    if !state.minion_conditions.life_lost_this_turn[usize::from(controller)] {
        return 0;
    }
    active_rule(state, unit, |card| match card.minion_condition()? {
        crate::sites::rules::MinionCondition::PowerIfLostLifeThisTurn { bonus } => Some(bonus),
        _ => None,
    }).unwrap_or(0)
}

pub(crate) fn conditional_keywords(state: &GameState, unit: &Unit, kw: &mut Keywords) {
    let controller = unit.before_conditional_control();
    if state.minion_conditions.ally_died_last_turn[usize::from(controller)]
        && has_active_rule(state, unit, |card| {
            card.minion_condition() == Some(crate::sites::rules::MinionCondition::ChargeAndLethalIfAllyDiedLastTurn)
        })
    {
        kw.0 |= Keywords::CHARGE | Keywords::LETHAL;
    }
}

pub(crate) fn hollow_one_disabled(state: &GameState, unit: &Unit) -> bool {
    // This condition itself disables the host. It must remain in force until
    // a qualifying death, even on a second pass through ongoing effects.
    !state.minion_conditions.hollow_one_enabled.contains(&unit.id)
        && unsilenced_rule(state, unit, |card| {
            (card.minion_condition() == Some(crate::sites::rules::MinionCondition::DisabledUntilNearbyMortalOrBeastDies))
                .then_some(())
        }).is_some()
}

pub(crate) fn king_arthur_active(state: &GameState) -> bool {
    state.units.iter().any(|unit| {
        has_active_rule(state, unit, |card| {
            card.minion_rule() == Some(MinionRule::EnforceOwnerControl)
        })
    })
}

pub(crate) fn apply_king_arthur_control(state: &mut GameState) {
    state.realm.owner_control = king_arthur_active(state);
    if !state.realm.owner_control {
        return;
    }
    for unit in &mut state.units {
        if unit.controller != unit.owner {
            unit.apply_control(unit.owner);
        }
    }
    for site in state.sites.iter_mut().flatten() {
        if site.controller != site.owner {
            let token = site.is_rubble_token();
            site.lend_to(site.owner);
            // A player who loses Rubble to this rule leaves it to nobody.
            site.is_rubble = token;
        }
    }
}

// --- Mana & Casting ---

pub(crate) fn extra_mana(state: &GameState, player: PlayerId) -> u16 {
    let mut bonus = 0u16;
    for unit in &state.units {
        if unit.controller == player && let Some(amount) = active_rule(state, unit, |card| match card.minion_rule()? {
            MinionRule::ManaPerNearbyEnemyAvatar { amount } => Some(amount),
            _ => None,
        }) {
            let count = state
                .units
                .iter()
                .filter(|other| {
                    other.is_avatar
                        && other.controller != player
                        && geometry::in_proximity(state, unit, other, true)
                })
                .count() as u16;
            bonus += amount * count;
        }
    }
    bonus
}

pub(crate) fn cast_cost_override(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    _cost: u16,
) -> Option<u16> {
    if card.minion_condition() == Some(crate::sites::rules::MinionCondition::FreeCastIfAlliedMortalDiedThisTurn)
        && state.minion_conditions.mortal_died_this_turn[usize::from(player)]
    {
        return Some(0);
    }
    None
}

/// "May be cast to any Elite or Unique site": sites added to the player's usual ones.
pub(crate) fn elite_or_unique_cast_sites(state: &GameState, card: CardId) -> u32 {
    if card.minion_condition() != Some(crate::sites::rules::MinionCondition::CastEliteOrUniqueDiesIfLeaves) {
        return 0;
    }
    state.sites.iter().flatten()
        .filter(|site| !site.is_rubble && matches!(site.card.def().rarity, Rarity::Elite | Rarity::Unique))
        .fold(0, |mask, site| mask | bit(site.sq))
}

pub(crate) fn record_castle_haunt_summon(state: &mut GameState, unit_id: u16, sq: u8) {
    if let Some(unit) = state.unit_index(unit_id).map(|i| &state.units[i])
        && unit.card.minion_condition() == Some(crate::sites::rules::MinionCondition::CastEliteOrUniqueDiesIfLeaves)
        && !state.minion_conditions.castle_haunt_sites.iter().any(|&(id, _)| id == unit_id)
    {
        state.minion_conditions.castle_haunt_sites.push((unit_id, sq));
    }
}

pub(crate) fn castle_haunt_left_site(state: &GameState, unit: &Unit) -> bool {
    if unit.card.minion_condition() != Some(crate::sites::rules::MinionCondition::CastEliteOrUniqueDiesIfLeaves)
        || unit.silenced
        || unit.is_disabled()
    {
        return false;
    }
    let Some(&(_, summoning_sq)) = state
        .minion_conditions
        .castle_haunt_sites
        .iter()
        .find(|&&(id, _)| id == unit.id)
    else {
        return false;
    };
    unit.sq != summoning_sq || unit.region == Region::Void
}

// --- Movement ---

impl Unit {
    pub(crate) fn active_minion_rule(&self) -> Option<MinionRule> {
        if self.silenced || self.is_disabled() { return None; }
        self.card.minion_rule()
    }
}

pub(crate) fn movement_terrain_wrap(state: &GameState, unit: &Unit) -> bool {
    has_active_rule(state, unit, |card| {
        matches!(card.minion_rule(), Some(MinionRule::WrapMovement { horizontal:true, .. }))
    })
}

fn can_enter_region(terrain: TerrainMasks, sq: u8, region: Region, kw: Keywords) -> bool {
    let b = bit(sq);
    match region {
        Region::Surface => (terrain.land | terrain.water) & b != 0 || kw.has(Keywords::VOIDWALK),
        Region::Void => terrain.void & b != 0 && kw.has(Keywords::VOIDWALK),
        Region::Underground => terrain.land & b != 0 && kw.has(Keywords::BURROWING),
        Region::Underwater => terrain.water & b != 0 && kw.has(Keywords::SUBMERGE),
    }
}

pub(crate) fn apply_movement_rules(
    state: &GameState,
    unit: &Unit,
    terrain: TerrainMasks,
    kw: Keywords,
    masks: &mut [u32; 4],
) {
    if kw.has(Keywords::IMMOBILE) {
        return;
    }
    if has_active_rule(state, unit, |card| {
        card.minion_condition() == Some(crate::sites::rules::MinionCondition::LeapOverAdjacentSites)
    }) {
        let (x, y) = xy_of(unit.sq);
        let sited = terrain.land | terrain.water;
        for (dx, dy) in [(1i8, 0i8), (-1, 0), (0, 1), (0, -1)] {
            let x1 = x as i8 + dx;
            let y1 = y as i8 + dy;
            let x2 = x as i8 + 2 * dx;
            let y2 = y as i8 + 2 * dy;
            if x1 >= 0
                && x1 < GRID_W as i8
                && y1 >= 0
                && y1 < GRID_H as i8
                && x2 >= 0
                && x2 < GRID_W as i8
                && y2 >= 0
                && y2 < GRID_H as i8
            {
                let sq1 = sq_of(x1 as usize, y1 as usize);
                let sq2 = sq_of(x2 as usize, y2 as usize);
                if sited & bit(sq1) != 0
                    && can_enter_region(terrain, sq2, Region::Surface, kw)
                    && geometry::legal_placement(state, unit, Loc { sq: sq2, region: Region::Surface }, terrain)
                {
                    masks[Region::Surface as usize] |= bit(sq2);
                }
            }
        }
    }
}

// --- Combat, Protection, Damage ---

impl Unit {
    /// Source protection prevents both explicit targeting and damage, including area damage.
    pub(crate) fn protected_from_card(&self, state: &GameState, source: CardId) -> bool {
        source.def().rarity == Rarity::Ordinary
            && has_active_rule(state, self, |card| card.minion_rule() == Some(MinionRule::ProtectionFromOrdinary))
    }
}

pub(crate) fn allies_protect_from_sites(state: &GameState, unit: &Unit) -> bool {
    state.units.iter().any(|guide| {
        guide.before_conditional_control() == unit.before_conditional_control()
            && has_active_rule(state, guide, |card| {
                matches!(card.minion_rule(), Some(MinionRule::ProtectAlliesFromSites { nearby }) if geometry::in_proximity(state, guide, unit, nearby))
            })
    })
}

pub(crate) fn nonstrike_factor(state: &GameState, source: &Unit) -> Option<i16> {
    active_rule(state, source, |card| match card.minion_rule()? {
        MinionRule::NearbyNonStrikeDamage { factor } => Some(factor),
        _ => None,
    })
}

pub(crate) fn nonstrike_factors<'a>(state: &'a GameState, target: &'a Unit) -> impl Iterator<Item = (&'a Unit, i16)> {
    state.units.iter().filter_map(move |source| {
        let factor = nonstrike_factor(state, source)?;
        geometry::in_proximity(state, source, target, true).then_some((source, factor))
    })
}

pub(crate) fn on_strike_finish(state: &mut GameState, source_id: u16, target_id: u16) {
    let Some(si) = state.unit_index(source_id) else {
        return;
    };
    let Some(ti) = state.unit_index(target_id) else {
        return;
    };
    let source = state.units[si];
    let target = state.units[ti];
    if let Some(MinionRule::DiscardOnAvatarStrike { count }) = source.active_minion_rule() && target.is_avatar {
        for _ in 0..count { crate::catalog::area_effects::strike_discard(state, &source, target.controller); }
    }
}

// --- Damage, Movement, Death & Turn Lifecycle ---

pub(crate) fn on_unit_damaged(state: &mut GameState, index: usize) {
    let unit = state.units[index];
    if unit.active_minion_rule() == Some(MinionRule::UntapOnFirstDamage)
        && !state.minion_conditions.gnarled_untapped_this_turn.contains(&unit.id)
    {
        state.untap_at(index);
        state.minion_conditions.gnarled_untapped_this_turn.push(unit.id);
    }
    if let Some(MinionRule::LeaveToken { token, on_damage: true, .. }) = unit.active_minion_rule() {
        crate::effects::summon_token(state, token, unit.controller, unit.sq, unit.region);
    }
}

pub(crate) fn on_avatar_life_lost(state: &mut GameState, player: PlayerId) {
    state.minion_conditions.life_lost_this_turn[usize::from(player)] = true;
}

pub(crate) fn on_unit_moved(state: &mut GameState, unit_id: u16, from: Loc) {
    let Some(ui) = state.unit_index(unit_id) else {
        return;
    };
    crate::catalog::minion_drags::on_unit_moved(state, unit_id, from);
    let unit = state.units[ui];
    if let Some(MinionRule::LeaveToken { token, on_move: true, .. }) = unit.active_minion_rule() && (unit.sq != from.sq || unit.region != from.region)
    {
        // The Army FAQ puts this trigger on entry. An opposing Pit resolves
        // first on the Army's turn, but a replacement may save the Army.
        let to = Loc { sq: unit.sq, region: unit.region };
        if unit.controller == state.active_player
            && let Some(site) = state.sites[usize::from(unit.sq)]
            && site.controller != unit.controller
            && matches!(site.card.site_contact(), Some(SiteContact::KillEnteringMinion { .. }))
            && !site.is_rubble
            && !state.site_is_silenced(site.sq)
            && !state.unit_ignores_site_abilities(&unit)
            && crate::hooks::movement::applies(state, site, &unit, Some(from), to)
        {
            crate::movement::pursuit::leave_token(state, unit_id, token, from);
            return;
        }
        crate::effects::summon_token(state, token, unit.controller, from.sq, from.region);
    }
}

/// Units that share a kill each made it, so `killers` holds every one of them.
pub(crate) fn on_unit_died(state: &mut GameState, unit: &Unit, killers: &[u16]) {
    let types = if unit.is_avatar { 0 } else { state.effective_minion_types(unit) };
    state.minion_conditions.ally_died_this_turn[usize::from(unit.controller)] = true;
    if let Some(MinionRule::KillKillersOtherAllies { nearby }) = unit.active_minion_rule()
    {
        let killers: Vec<Unit> = killers.iter().filter_map(|&id| state.unit_index(id)).map(|i| state.units[i]).collect();
        let to_kill: Vec<u16> = state
            .units
            .iter()
            .filter(|other| {
                !other.is_avatar
                    && killers.iter().any(|killer| {
                        other.id != killer.id
                            && other.controller == killer.controller
                            && geometry::in_proximity(state, killer, other, nearby)
                    })
            })
            .map(|other| other.id)
            .collect();
        for id in to_kill {
            crate::effects::kill_minion(state, id);
        }
    }
    if types & MORTAL_MINION_TYPE != 0 {
        state.minion_conditions.mortal_died_this_turn[usize::from(unit.controller)] = true;
    }
    if types & (MORTAL_MINION_TYPE | BEAST_MINION_TYPE) != 0 {
        let mut to_enable = Vec::new();
        for other in &state.units {
            if hollow_one_disabled(state, other)
                && !crate::catalog::site_triggers::holds_disable(state, other)
                && geometry::in_proximity(state, other, unit, true)
            {
                to_enable.push(other.id);
            }
        }
        state.minion_conditions.hollow_one_enabled.extend(to_enable);
    }
    for &killer in killers {
        if unit.is_avatar {
            break;
        }
        let Some(ki) = state.unit_index(killer) else { continue };
        let killer = state.units[ki];
        if state.belongs_to(&killer, GIANT_MINION_TYPE)
            && let Some(power) = state.units.iter().find_map(|u| {
                let MinionRule::GiantsBanishKills { power } = u.active_minion_rule()? else {return None};
                (u.controller == killer.controller).then_some(power)
            })
        {
            state.units[ki].power_mod = state.units[ki].power_mod.saturating_add(power);
            if !state.unit_is_token(unit) && !state.minion_conditions.blunderbore_banish.contains(&unit.id) {
                state.minion_conditions.blunderbore_banish.push(unit.id);
            }
        }
    }
}

pub(crate) fn silencing_snow_mask(state: &GameState) -> u32 {
    state
        .minion_conditions
        .silencing_snow
        .iter()
        .fold(0u32, |mask, &(sq, _)| mask | bit(sq))
}

pub(crate) fn on_turn_start(state: &mut GameState, player: PlayerId) {
    state.minion_conditions.silencing_snow.retain(|&(_, p)| p != player);
}

pub(crate) fn on_turn_end(state: &mut GameState, ending_player: PlayerId) {
    let opp = 1 - ending_player;
    state.minion_conditions.ally_died_last_turn[usize::from(opp)] =
        state.minion_conditions.ally_died_this_turn[usize::from(opp)];
    state.minion_conditions.ally_died_this_turn = [false; 2];
    state.minion_conditions.life_lost_this_turn = [false; 2];
    state.minion_conditions.mortal_died_this_turn = [false; 2];
    state.minion_conditions.gnarled_untapped_this_turn.clear();
    state.minion_conditions.proceed_to_end_phase = false;
    state.minion_conditions.in_end_phase = false;
}

// --- Skeleton Sacrifice Cemetery Summons (Barrow Wight, Bone Jumble, Fowl Bones) ---

fn can_sacrifice(state: &GameState, unit: &Unit) -> bool {
    // The ability is the cemetery card's, so the token need not have any.
    unit.card.eligible_for_skeleton_sacrifice() && state.unit_is_token(unit)
}

pub(crate) fn skeleton_sacrifice_choices(
    state: &GameState,
    skeleton: &Unit,
    out: &mut Vec<crate::engine::Action>,
) {
    if !can_sacrifice(state, skeleton) {
        return;
    }
    let player = skeleton.controller;
    if player != state.active_player {
        return;
    }
    let mana = state.available_mana(player);
    for (idx, card) in state.controlled_cemetery(player).iter().enumerate() {
        let cost = match card.minion_condition() {
            Some(crate::sites::rules::MinionCondition::SacrificeSkeletonToSummonFromCemetery {
                mana_cost,
                ..
            }) => u16::from(mana_cost),
            _ => continue,
        };
        if mana >= cost {
            out.push(crate::engine::Action::activate(
                skeleton.id,
                Activation::SacrificeToSummon { from: SummonSource::Cemetery, index: idx },
            ));
        }
    }
}

pub(crate) fn resolve_skeleton_sacrifice_summon(
    state: &mut GameState,
    player: PlayerId,
    skeleton_id: u16,
    idx: usize,
) -> Result<(), ActionError> {
    let Some(si) = state.unit_index(skeleton_id) else {
        return Err(ActionError::RuleViolation("missing Skeleton"));
    };
    let skeleton = state.units[si];
    if skeleton.controller != player || !can_sacrifice(state, &skeleton) {
        return Err(ActionError::RuleViolation("must sacrifice a Skeleton token you control"));
    }
    let owner = state.effective_cemetery_owner(player);
    let card = *state.players[usize::from(owner)].cemetery
        .get(idx)
        .ok_or("invalid cemetery index")?;
    let (cost, region) = match card.minion_condition() {
        Some(crate::sites::rules::MinionCondition::SacrificeSkeletonToSummonFromCemetery {
            mana_cost,
            use_skeleton_region,
        }) => (
            mana_cost,
            if use_skeleton_region {
                skeleton.region
            } else {
                Region::Surface
            },
        ),
        _ => return Err(ActionError::RuleViolation("unsupported cemetery minion")),
    };
    if !state.pay_mana(player, cost) {
        return Err(ActionError::InsufficientResources("insufficient mana"));
    }
    crate::effects::sacrifice_minion(state, skeleton.id);
    let summoned = state.players[usize::from(owner)].remove_cemetery_card(idx);
    let dest = Loc { sq: skeleton.sq, region };
    crate::summon::enter(
        state,
        summoned,
        owner,
        player,
        dest,
    );
    Ok(())
}

// --- Script Hook Helpers ---

pub fn set_avatar_max_life(state: &mut GameState, player: PlayerId, max_life: i16) {
    let Some(avatar) = state.avatar_of_mut(player) else { return };
    let cap = max_life.max(0);
    avatar.max_life = Some(cap);
    if avatar.life > cap {
        crate::effects::set_avatar_life(state, player, cap);
    }
}

pub fn add_silencing_snow(state: &mut GameState, sq: u8, until_controller: PlayerId) {
    state.minion_conditions.silencing_snow.push((sq, until_controller));
}

pub fn set_proceed_to_end_phase(state: &mut GameState) {
    state.minion_conditions.proceed_to_end_phase = !state.minion_conditions.in_end_phase;
}

/// Give a unit to a player for good, until a newer control effect.
pub fn set_unit_controller(state: &mut GameState, unit_id: u16, new_controller: PlayerId) {
    if let Some(idx) = state.unit_index(unit_id) {
        let began = state.control_timestamp();
        state.units[idx].mesmerism = Some((new_controller, began));
    }
    state.refresh_ongoing_effects();
}

pub fn banish_cemetery_card(state: &mut GameState, owner: PlayerId, index: usize) -> Option<CardId> {
    let seat = &mut state.players[usize::from(owner)];
    if index >= seat.cemetery.len() {
        return None;
    }
    let card = seat.remove_cemetery_card(index);
    seat.banished.push(card);
    Some(card)
}

pub fn discard_hand_card(state: &mut GameState, player: PlayerId, index: usize) -> Option<CardId> {
    let seat = &mut state.players[usize::from(player)];
    if index >= seat.hand.len() {
        return None;
    }
    Some(crate::effects::discard_at(state, player, index))
}

pub fn banish_artifact_id(state: &mut GameState, artifact_id: u16) -> bool {
    if let Some(pos) = state.artifacts.iter().position(|a| a.id == artifact_id) {
        let _ = crate::ecs::lifecycle::remove_artifact_at(
            state,
            pos,
            crate::ecs::lifecycle::ArtifactDestination::Banished,
            crate::ecs::lifecycle::ArtifactOrder::KeepOrder,
        );
        return true;
    }
    false
}
