//! Implementations for Artifacts and Avatars.

use crate::artifact_activation::{Equipment, WeaponDamage, helpers, tap_crew};
use crate::cards::{CardId, CardType, Keywords};
use crate::catalog::artifacts_avatars::artifact_used_this_turn;
use crate::ecs::geometry;
use crate::ecs::lifecycle::{
    ArtifactDestination, ArtifactOrder, NewEntity, SpawnPlan, remove_artifact_at,
};
use crate::effects::{
    EffectCtx, kill_unit_id,
    summon_token,
};
use crate::engine::{Action, Activation, LaunchCost, PowerGain};
use crate::resolution::declared_draw::{self, Completion};
use crate::generated_rule_permissions::EquipmentRule as Rule;
use crate::grid::{
    CardinalDirection, GRID_H, Loc, NUM_SQUARES, Region, bit, nearby_mask, xy_of,
};
use crate::state::{Artifact, GameState, PlayerId, Unit};

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Effects {
    /// Physical costs off the board through the activation and its nested effects.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub activation_sacrifices: Vec<(PlayerId, CardId)>,
    #[cfg_attr(feature = "serde", serde(rename = "avatar_of_fire_turn"))]
    pub fire_site_spell_turn: [u16; 2],
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "serde", serde(rename = "frost_mage_encased"))]
    pub encased_units: Vec<(u16, PlayerId)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "serde", serde(rename = "hemogoblet_contents"))]
    pub stored_sacrifice_power: Vec<(u16, i16)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "serde", serde(rename = "merlins_staff_casts"))]
    pub bearer_magic_casts: Vec<(u16, u16)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "serde", serde(rename = "love_potion_controls"))]
    /// Controlled unit, bearer, new controller and when the effect began.
    pub control_until_bearer_leaves: Vec<(u16, u16, PlayerId, u16)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "serde", serde(rename = "immortal_throne_levels"))]
    pub artifact_levels: Vec<(u16, u16)>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        activation_sacrifices: Vec::new(),
        fire_site_spell_turn: [0; 2],
        encased_units: Vec::new(),
        stored_sacrifice_power: Vec::new(),
        bearer_magic_casts: Vec::new(),
        control_until_bearer_leaves: Vec::new(),
        artifact_levels: Vec::new(),
    };
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.activation_sacrifices.is_empty()
            && self.fire_site_spell_turn == [0, 0]
            && self.encased_units.is_empty()
            && self.stored_sacrifice_power.is_empty()
            && self.bearer_magic_casts.is_empty()
            && self.control_until_bearer_leaves.is_empty()
            && self.artifact_levels.is_empty()
    }
}

pub(crate) fn in_back_row(sq: u8, player: PlayerId) -> bool {
    let (_, row) = xy_of(sq);
    if player == 0 {
        row == 0
    } else {
        row == GRID_H - 1
    }
}

fn contributions<T>(
    state: &GameState,
    select: impl Fn(Rule) -> Option<T>,
) -> impl Iterator<Item = (Artifact, T)> {
    state.artifact_sources().filter_map(move |a| {
        let value = select(a.card.equipment_rule()?)?;
        (!state.artifact_silenced_by_acid_rain(&a)).then_some((a, value))
    })
}
fn disables(card: CardId) -> bool {
    matches!(card.equipment_rule(), Some(Rule::DisableBearer { .. }))
}
fn spellcaster(card: CardId) -> bool {
    matches!(card.equipment_rule(), Some(Rule::Spellcaster { .. }))
}

pub(crate) fn has_disabling_artifact(state: &GameState) -> bool {
    state
        .artifacts
        .iter()
        .any(|a| disables(a.card) && !state.artifact_silenced_by_acid_rain(a))
}

pub(crate) fn artifact_disables_unit(state: &GameState, unit: &Unit) -> bool {
    !unit.is_avatar && state.bears_active(unit, disables)
}

pub(crate) fn unit_silenced_by_artifact(state: &GameState, unit: &Unit) -> bool {
    state.bears_active(unit, |c| {
        c.equipment_rule() == Some(Rule::SilenceAndReattach)
    })
}

/// Codex, Can't Drop. A voluntary drop and an instruction to drop check
/// the same prohibitions. Losing the bearer entirely is a separate rule.
pub(crate) fn can_drop_artifact(state: &GameState, bearer: &Unit, artifact: &Artifact) -> bool {
    !state.unit_keywords(bearer).has(Keywords::UNIT_CANT_DROP)
        && (!artifact.card.def().keywords.has(Keywords::CANT_DROP)
            || state.artifact_silenced_by_acid_rain(artifact))
        && !crate::catalog::sites_auras::cursed_iron_blocks_drop(state, artifact)
}

pub(crate) fn is_encased_in_ice(state: &GameState, unit_id: u16) -> bool {
    state
        .equipment_rules
        .encased_units
        .iter()
        .any(|&(id, _)| id == unit_id)
}

pub(crate) fn grants_bearer_keywords(state: &GameState, unit: &Unit) -> Keywords {
    let mut kw = Keywords::default();
    for artifact in state.active_bearer_artifacts(unit) {
        if matches!(
            artifact.card.artifact_activation(),
            Some(crate::artifact_activation::Ability::Equipment(
                Equipment::PiercingThrow {
                    strike_first: true,
                    ..
                },
            ))
        ) {
            kw.0 |= Keywords::STRIKE_FIRST;
        }
        if spellcaster(artifact.card) {
            kw.0 |= Keywords::SPELLCASTER;
        }
    }
    kw
}

pub(crate) fn bearer_grants_spellcaster(state: &GameState, unit: &Unit) -> bool {
    state.bears_active(unit, spellcaster)
}

pub(crate) fn bearer_power_bonus(state: &GameState, unit: &Unit) -> i16 {
    let Some(power) =
        state
            .active_bearer_artifacts(unit)
            .find_map(|a| match a.card.equipment_rule() {
                Some(Rule::Spellcaster { power_per_cast }) => Some(power_per_cast),
                _ => None,
            })
    else {
        return 0;
    };
    state
        .equipment_rules
        .bearer_magic_casts
        .iter()
        .find_map(|&(uid, count)| (uid == unit.id).then_some((count as i16).saturating_mul(power)))
        .unwrap_or(0)
}

pub(crate) fn record_bearer_magic_cast(state: &mut GameState, caster_id: u16) {
    let Some(unit) = state.unit_index(caster_id).map(|i| state.units[i]) else {
        return;
    };
    if !state.bears_active(&unit, spellcaster) {
        return;
    }
    if let Some(entry) = state
        .equipment_rules
        .bearer_magic_casts
        .iter_mut()
        .find(|(id, _)| *id == caster_id)
    {
        entry.1 = entry.1.saturating_add(1);
    } else {
        state
            .equipment_rules
            .bearer_magic_casts
            .push((caster_id, 1));
    }
}

/// A strike happens at the location of the struck unit, wherever the striker is.
pub(crate) fn strike_factors<'a>(
    state: &'a GameState,
    target: &'a Unit,
) -> impl Iterator<Item = (Artifact, i16)> + 'a {
    let wrap = state.edges_connected();
    contributions(state, |rule| match rule {
        Rule::NearbyStrikes { factor, .. } => Some(factor),
        _ => None,
    })
    .filter(move |(mask, _)| {
        let at = Loc { sq: mask.sq, region: mask.region };
        geometry::overlaps_area(state, target, at, nearby_mask(mask.sq, wrap))
    })
}

pub(crate) fn strike_caps<'a>(state: &'a GameState, source: &'a Unit) -> impl Iterator<Item = (Artifact, i16)> + 'a {
    let wrap = state.edges_connected();
    contributions(state, |rule| match rule {
        Rule::CapNearbyStrikes { amount, .. } => Some(amount),
        _ => None,
    })
    .filter(move |(harp, _)| {
        let at = Loc { sq: harp.sq, region: harp.region };
        geometry::overlaps_area(state, source, at, nearby_mask(harp.sq, wrap))
    })
}

/// Golden Harp covers life loss from a unit's own abilities too. A unit that has died caused
/// the loss from where it was.
pub(crate) fn cap_life_loss(state: &GameState, ctx: &crate::effects::EffectCtx, amount: i16) -> i16 {
    if ctx.is_non_unit_source(state) {
        return amount;
    }
    if let Some(unit) = ctx.source_unit.and_then(|id| state.live_unit(id)) {
        return cap_strike_amount(state, &unit, amount);
    }
    let wrap = state.edges_connected();
    contributions(state, |rule| match rule {
        Rule::CapNearbyStrikes { amount, .. } => Some(amount),
        _ => None,
    })
    .filter(|(harp, _)| harp.region == ctx.region && nearby_mask(harp.sq, wrap) & bit(ctx.sq) != 0)
    .fold(amount, |amount, (_, cap)| amount.min(cap))
}

/// Life loss from an undefended site strike uses the same source range as unit damage.
pub(crate) fn cap_strike_amount(state: &GameState, source: &Unit, amount: i16) -> i16 {
    strike_caps(state, source).fold(amount, |amount, (_, cap)| amount.min(cap))
}

pub(crate) fn modifies_strikes(card: CardId) -> bool {
    matches!(card.equipment_rule(), Some(Rule::NearbyStrikes { .. } | Rule::CapNearbyStrikes { .. }))
}

/// Panpipes of Pnom and Golden Harp name no target, so they cover damage to sites too.
pub(crate) fn site_strike_damage(state: &GameState, source: &Unit, amount: i16) -> i16 {
    let least = crate::catalog::artifacts_avatars::panpipes_minimum_damage(state, source).unwrap_or(0);
    cap_strike_amount(state, source, amount.max(least))
}

pub(crate) fn unit_must_attack_mask_of_mayhem(state: &GameState, unit: &Unit) -> bool {
    if unit.is_avatar {
        return false;
    }
    let wrap = state.edges_connected();
    contributions(state, |rule| match rule {
        Rule::NearbyStrikes { mandatory, .. } => mandatory.then_some(()),
        _ => None,
    })
    .any(|(mask, _)| {
        geometry::overlaps_area(
            state,
            unit,
            Loc {
                sq: mask.sq,
                region: mask.region,
            },
            nearby_mask(mask.sq, wrap),
        )
    })
}

pub(crate) fn attacks_are_mandatory_somewhere(state: &GameState) -> bool {
    contributions(state, |rule| match rule {
        Rule::NearbyStrikes { mandatory, .. } => mandatory.then_some(()),
        _ => None,
    })
    .next()
    .is_some()
}

/// Eligible barriers and their per-event break thresholds.
pub(crate) fn allied_damage_barrier<'a>(
    state: &'a GameState,
    target: &'a Unit,
) -> impl Iterator<Item = (u16, i16)> + 'a {
    contributions(state, |rule| match rule {
        Rule::PreventAlliedDamage { break_at, .. } => Some(break_at),
        _ => None,
    }).filter_map(move |(artifact, threshold)| {
        let loc = Loc { sq: artifact.sq, region: artifact.region };
        (state.artifact_controller(&artifact) == Some(target.controller)
            && geometry::occupies(state, target, loc)).then_some((artifact.id, threshold))
    })
}

pub(crate) fn break_damage_barrier(state: &mut GameState, artifact_id: u16) {
    if let Some(slot) = state.artifacts.iter().position(|a| a.id == artifact_id) {
        let _ = remove_artifact_at(
            state,
            slot,
            ArtifactDestination::Cemetery,
            ArtifactOrder::KeepOrder,
        );
    } else if let Some(slot) = state.unit_index(artifact_id) {
        state.units[slot].request_destruction();
    }
}

/// Returns the Avatars that took a death blow.
pub(crate) fn on_unit_damaged(state: &mut GameState, unit_id: u16, amount: i16, dealer: PlayerId) -> u8 {
    if amount <= 0 {
        return 0;
    }
    let Some(ui) = state.unit_index(unit_id) else {
        return 0;
    };
    let unit = state.units[ui];
    if unit.card.artifact_ability() == Some(crate::sites::rules::ArtifactAbility::MirrorLifeLink)
        && !unit.silenced && !unit.is_disabled()
    {
        // "Damage it takes is dealt to you as well", so it can be a death blow.
        return crate::effects::damage_controller(state, &unit, amount, dealer);
    }
    0
}

pub(crate) fn on_unit_summoned(state: &mut GameState, unit_id: u16) {
    let Some(ui) = state.unit_index(unit_id) else {
        return;
    };
    let unit = state.units[ui];
    if unit.is_avatar {
        return;
    }
    if !unit.card.court_guest() {
        return;
    }
    let tables: smallvec::SmallVec<[(Artifact, _); 2]> = contributions(state, |rule| match rule {
        Rule::BackRowCourt { draw } => Some(draw),
        _ => None,
    }).collect();
    for (table, draw) in tables {
        if state.artifact_controller(&table) == Some(unit.controller)
            && geometry::occupies(
                state,
                &unit,
                Loc {
                    sq: table.sq,
                    region: table.region,
                },
            )
        {
            declared_draw::start(state, unit.controller, table.card, draw, Completion::Resume);
        }
    }
}

/// A magic with X in its cost has a cost only while it is cast: see `PreparedMagic::cost_as_played`.
pub(crate) fn level_artifacts_matching_cost(state: &mut GameState, player: PlayerId, card: CardId) {
    if let Some(cost) = printed_cost(card) {
        level_artifacts_at_cost(state, player, cost);
    }
}

/// Playing a site costs 0 (FAQ).
pub(crate) fn printed_cost(card: CardId) -> Option<u16> {
    let def = card.def();
    if def.card_type == CardType::Site { Some(0) } else { def.cost.map(u16::from) }
}

pub(crate) fn level_artifacts_at_cost(state: &mut GameState, player: PlayerId, cost: u16) {
    let thrones: smallvec::SmallVec<[(Artifact, _); 2]> = contributions(state, |rule| match rule {
        Rule::LevelOnMatchingCost { draw, .. } => Some(draw),
        _ => None,
    }).collect();
    for (item, draw) in thrones {
        if artifact_level(state, item.id) == cost {
            declared_draw::start(state, player, item.card, draw,
                Completion::AddArtifactLevel { id: item.id });
        }
    }
}

fn artifact_level(state: &GameState, source: u16) -> u16 {
    state.equipment_rules.artifact_levels.iter()
        .find_map(|&(id, level)| (id == source).then_some(level))
        .unwrap_or(0)
}

pub(crate) fn add_artifact_level(state: &mut GameState, source: u16) {
    if state.artifact_source(source).is_none() { return; }
    let levels = &mut state.equipment_rules.artifact_levels;
    if let Some((_, level)) = levels.iter_mut().find(|(id, _)| *id == source) {
        *level = level.saturating_add(1);
    } else {
        levels.push((source, 1));
    }
}

pub(crate) fn artifact_level_winner(state: &GameState) -> Option<PlayerId> {
    for (throne, win_at) in contributions(state, |rule| match rule {
        Rule::LevelOnMatchingCost { win_at, .. } => Some(win_at),
        _ => None,
    }) {
        if artifact_level(state, throne.id) < win_at {
            continue;
        }
        let loc = Loc {
            sq: throne.sq,
            region: throne.region,
        };
        // "Alone here" means no other units at the location (FAQ).
        let mut here = state.units.iter().filter(|u| geometry::occupies(state, u, loc));
        if let Some(first) = here.next()
            && first.is_avatar
            && here.next().is_none()
        {
            return Some(first.controller);
        }
    }
    None
}

/// The caller refreshes ongoing effects once the unit has left.
pub(crate) fn on_equipped_unit_departure(state: &mut GameState, unit_id: u16) {
    let grants = &mut state.equipment_rules.control_until_bearer_leaves;
    grants.retain(|&(controlled, bearer, ..)| controlled != unit_id && bearer != unit_id);
}

pub(crate) fn on_picked_up(state: &mut GameState, player: PlayerId, cargo: &[u16]) {
    for id in cargo {
        if let Some(a) = state.artifacts.iter().find(|artifact| artifact.id == *id)
            && a.card.artifact_ability()
                == Some(crate::sites::rules::ArtifactAbility::PickupDrawAndTeleport)
            && !state.artifact_silenced_by_acid_rain(a)
        {
            declared_draw::start(state, player, a.card, 1,
                Completion::TeleportArtifact { id: a.id });
        }
    }
}

pub(crate) fn teleport_artifact(state: &mut GameState, id: u16, player: PlayerId) {
    let Some(item) = state.artifacts.iter().find(|a| a.id == id) else { return };
    let ctx = crate::effects::EffectCtx {
        source_card: item.card,
        source_unit: None,
        controller: player,
        sq: item.sq,
        region: item.region,
        target_unit: None,
        target_sq: None,
    };
    let landing = crate::random::Continuation::TeleportArtifact { ctx, id };
    if let Some(sq) = crate::random::determine(state, player, &crate::random::SQUARES, landing) {
        land_artifact(state, id, sq as u8);
    }
}

pub(crate) fn land_artifact(state: &mut GameState, id: u16, sq: u8) {
    let Some(slot) = state.artifacts.iter().position(|a| a.id == id) else { return };
    let region = if state.sites[usize::from(sq)].is_none() { Region::Void } else { Region::Surface };
    let item = &mut state.artifacts[slot];
    item.carried_by = None;
    item.sq = sq;
    item.region = region;
}

pub(crate) fn sync_opponent_turn_artifacts(state: &mut GameState, active_player: PlayerId) {
    // Revert before animating to free slots for the other side.
    let mut to_revert: Vec<u16> = state
        .units
        .iter()
        .filter(|u| {
            !u.is_avatar
                && u.card.artifact_ability()
                    == Some(crate::sites::rules::ArtifactAbility::AnimateOnOpponentTurn)
                && u.controller == active_player
        })
        .map(|u| u.id)
        .collect();
    to_revert.sort_unstable();
    for uid in to_revert {
        if let Some(ui) = state.unit_index(uid) {
            let unit = state.units[ui];
            let copied = state.copied_tokens.contains(&uid);
            if let Ok(entry) = SpawnPlan::prepare(
                state,
                NewEntity::Artifact(Artifact {
                    id: 0,
                    card: unit.card,
                    owner: unit.owner,
                    controller: unit.controller,
                    sq: unit.sq,
                    region: unit.region,
                    carried_by: None,
                    // It turns back in its controller's Start Phase, when their cards untap.
                    tapped: false,
                    facing: 0,
                }),
            ) && crate::ecs::lifecycle::remove_unit_at(state, ui).is_ok()
            {
                let plan = if copied {
                    entry.as_copied_token()
                } else {
                    entry
                };
                let id = state.next_id;
                plan.commit(state);
                state.artifact_originals.extend(unit.copied_from.map(|card| (id, card)));
            }
        }
    }
    let mut to_animate: Vec<u16> = state
        .artifacts
        .iter()
        .filter(|a| {
            a.card.artifact_ability()
                == Some(crate::sites::rules::ArtifactAbility::AnimateOnOpponentTurn)
                && a.carried_by.is_none()
                && !state.artifact_silenced_by_acid_rain(a)
                && state.artifact_controller(a) == Some(1 - active_player)
        })
        .map(|a| a.id)
        .collect();
    to_animate.sort_unstable();
    for aid in to_animate {
        if let Some(slot) = state.artifacts.iter().position(|a| a.id == aid) {
            let artifact = state.artifacts[slot];
            let copied = state.artifact_copies.contains(&aid);
            let mut unit = crate::summon::entry_unit(
                state,
                artifact.card,
                artifact.owner,
                artifact.controller,
                Loc {
                    sq: artifact.sq,
                    region: artifact.region,
                },
            );
            unit.copied_from = state.artifact_original(aid);
            unit.entered_turn = state.turn.saturating_sub(1);
            unit.tapped = artifact.tapped;
            if let Ok(plan) = SpawnPlan::prepare(state, NewEntity::Unit(unit))
                && remove_artifact_at(
                    state,
                    slot,
                    ArtifactDestination::Gone,
                    ArtifactOrder::KeepOrder,
                )
                .is_ok()
            {
                let plan = if copied { plan.as_copied_token() } else { plan };
                plan.commit(state);
            }
        }
    }
}

fn banishes_other_equipment(card: CardId) -> bool {
    card.artifact_ability()
        == Some(crate::sites::rules::ArtifactAbility::CastOntoCarriedArtifactToBanish)
}

/// The artifacts that Just a Rock can banish from its new bearer.
pub(crate) fn artifacts_beside(state: &GameState, rock: u16) -> smallvec::SmallVec<[u16; 4]> {
    let Some(bearer) = state.artifacts.iter()
        .find(|artifact| artifact.id == rock && banishes_other_equipment(artifact.card))
        .and_then(|artifact| artifact.carried_by)
    else {
        return smallvec::SmallVec::new();
    };
    state.artifacts.iter()
        .filter(|artifact| artifact.carried_by == Some(bearer) && artifact.id != rock)
        .map(|artifact| artifact.id)
        .collect()
}

pub(crate) fn banish_artifact(state: &mut GameState, id: u16) {
    if let Some(slot) = state.artifacts.iter().position(|artifact| artifact.id == id) {
        let _ = remove_artifact_at(state, slot, ArtifactDestination::Banished, ArtifactOrder::KeepOrder);
    }
}

pub(crate) fn targets_enemy_bearer(card: CardId) -> bool {
    matches!(card.equipment_rule(), Some(Rule::DisableBearer { enemy_allowed: true }))
}

pub(crate) fn equipment_allows_bearer(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    unit: &Unit,
) -> bool {
    if targets_enemy_bearer(card) {
        !unit.is_avatar && unit.controller != player && !unit.protected_from_card(state, card)
    } else if banishes_other_equipment(card) {
        state
            .artifacts
            .iter()
            .any(|a| a.carried_by == Some(unit.id))
    } else {
        false
    }
}

/// The spell a hand card can supply. Site play still uses the underlying card.
pub(crate) fn hand_spell(state: &GameState, player: PlayerId, physical: CardId) -> CardId {
    physical.fire_site_spell().filter(|_| fire_site_spell_active(state, player)).unwrap_or(physical)
}

fn fire_site_spell_active(state: &GameState, player: PlayerId) -> bool {
    state.equipment_rules.fire_site_spell_turn[usize::from(player)] == state.turn
        && state
            .avatar_of(player)
            .is_some_and(|a| !a.silenced && !a.is_disabled())
}

fn cemetery_choices(
    state: &GameState, player: PlayerId,
) -> impl Iterator<Item = (PlayerId, usize, CardId)> + Clone + '_ {
    let affordable = state.can_pay_access(player, 0);
    [player, 1 - player].into_iter()
        .filter(move |&owner| affordable && !crate::catalog::site_triggers::cemetery_protected_from_opponent(state, owner, player))
        .flat_map(move |owner| state.players[usize::from(owner)].cemetery.iter()
            .copied().enumerate().map(move |(index, card)| (owner, index, card)))
}

fn launch_choices(
    source: u16,
    mut helpers: impl Iterator<Item = u16>,
    mut costs: impl Iterator<Item = (LaunchCost, usize)> + Clone,
    area: u32,
    selected: Option<Activation>,
    mut emit: impl FnMut(Action),
) {
    if let Some(choice) = selected {
        if let Activation::LaunchAt { helper_id, cost, index, sq } = choice
            && usize::from(sq) < NUM_SQUARES
            && area & crate::grid::bit(sq) != 0
            && helpers.any(|id| id == helper_id)
            && costs.any(|payment| payment == (cost, index))
        {
            emit(Action::activate(source, choice));
        }
        return;
    }
    for helper_id in helpers {
        for (cost, index) in costs.clone() {
            for sq in geometry::squares(area) {
                emit(Action::activate(source, Activation::LaunchAt { helper_id, sq, cost, index }));
            }
        }
    }
}

pub(crate) fn offer_artifact_abilities(
    state: &GameState,
    player: PlayerId,
    artifact: &Artifact,
    rule: Equipment,
    selected: Option<Activation>,
    mut emit: impl FnMut(Action),
) {
    match rule {
        Equipment::BanishToSummon(_) => {
            if state.artifact_controller(artifact) == Some(player)
                && state.active_player == player
                && !artifact_used_this_turn(state, artifact.id)
            {
                for (owner, index, _) in cemetery_choices(state, player) {
                    emit(Action::activate(artifact.id, Activation::BanishFromCemetery { owner, index }));
                }
            }
            return;
        }
        Equipment::StoreSacrifice => {
            if state.artifact_controller(artifact) == Some(player)
                && state.active_player == player
                && !artifact_used_this_turn(state, artifact.id)
            {
                let stored = state
                    .equipment_rules
                    .stored_sacrifice_power
                    .iter()
                    .find_map(|&(id, pwr)| (id == artifact.id).then_some(pwr));
                if stored.is_some() {
                    for gain in [PowerGain::Mana, PowerGain::Life] {
                        emit(Action::activate(artifact.id, Activation::SpendPower(gain)));
                    }
                } else {
                    let here = Loc { sq: artifact.sq, region: artifact.region };
                    for u in &state.units {
                        if !u.is_avatar && u.controller == player && geometry::occupies(state, u, here) {
                            emit(Action::activate(artifact.id, Activation::StorePower { unit_id: u.id }));
                        }
                    }
                }
            }
            return;
        }
        _ => {}
    }

    let Some(bearer_id) = artifact.carried_by else {
        return;
    };
    let Some(bearer) = state.unit_index(bearer_id).map(|i| state.units[i]) else {
        return;
    };
    // Launchers have their own abilities. The others grant an ability to
    // the bearer, who must also control the item if the cost sacrifices it.
    let launcher = matches!(rule, Equipment::LaunchDeadMinion | Equipment::LaunchDiscard);
    if !launcher && (bearer.controller != player || bearer.is_disabled() || !state.artifacts_modify(&bearer)) {
        return;
    }
    if (launcher || matches!(rule, Equipment::Purify | Equipment::ControlHere))
        && state.artifact_controller(artifact) != Some(player)
    {
        return;
    }

    match rule {
        Equipment::Purify | Equipment::PiercingThrow { .. } => {
            if state.can_pay_tap_cost(&bearer) {
                for dir in CardinalDirection::ALL {
                    emit(Action::activate(artifact.id, Activation::Aim(dir)));
                }
            }
        }
        Equipment::TeleportAndKill => {
            if state.can_pay_tap_cost(&bearer) {
                for target in &state.units {
                    if target.is_avatar {
                        continue;
                    }
                    if target.footprint.is_some() {
                        for at in geometry::locations(state, target) {
                            emit(Action::activate(artifact.id, Activation::UnitAt {
                                unit_id: target.id,
                                at,
                            }));
                        }
                    } else {
                        emit(Action::activate(artifact.id, Activation::Printed {
                            slot: 0,
                            target_sq: None,
                            target_unit: Some(target.id),
                        }));
                    }
                }
            }
        }
        Equipment::ControlHere => {
            for target in &state.units {
                if !target.is_avatar
                    && target.controller != player
                    && geometry::occupies(state, target, Loc { sq: artifact.sq, region: artifact.region })
                    && state.can_target_unit(&bearer, target)
                {
                    emit(Action::ActivateAbility {
                        source_id: artifact.id,
                        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(target.id) },
                    });
                }
            }
        }
        Equipment::LaunchDeadMinion | Equipment::LaunchDiscard if state.can_pay_tap_cost(&bearer) => {
            let here = Loc { sq: artifact.sq, region: artifact.region };
            let area = state.terrain_masks().within_steps(here.region, bit(here.sq), 3);
            let helpers = helpers(state, player, bearer_id, here);
            if matches!(rule, Equipment::LaunchDeadMinion) {
                let costs = cemetery_choices(state, player).filter_map(|(owner, index, card)| {
                    (card.def().cast_type() == CardType::Minion)
                        .then_some((LaunchCost::Banish { owner }, index))
                });
                launch_choices(artifact.id, helpers, costs, area, selected, emit);
            } else {
                let costs = (0..state.players[usize::from(player)].hand.len())
                    .map(|index| (LaunchCost::Discard, index));
                launch_choices(artifact.id, helpers, costs, area, selected, emit);
            }
        }
        _ => {}
    }
}

pub(crate) fn activate_artifact_ability(
    state: &mut GameState,
    player: PlayerId,
    artifact: Artifact,
    rule: Equipment,
    action: Action,
) -> Result<Option<WeaponDamage>, &'static str> {
    let Action::ActivateAbility { ability, .. } = action else {
        unreachable!("validated artifact activation")
    };
    match (rule, ability) {
        (Equipment::BanishToSummon(token), Activation::BanishFromCemetery { owner, index }) => {
            let fee = state.pay_access(player).ok_or("not enough mana for cemetery access")?;
            crate::catalog::minion_conditions::banish_cemetery_card(state, owner, index, fee)
                .ok_or("missing cemetery card")?;
            state.artifact_used_turn.push((artifact.id, state.turn));
            summon_token(
                state,
                token,
                player,
                artifact.sq,
                artifact.region,
            );
        }
        (Equipment::StoreSacrifice, Activation::SpendPower(gain)) => {
            let contents = &mut state.equipment_rules.stored_sacrifice_power;
            let pos = contents.iter().position(|&(id, _)| id == artifact.id).ok_or("no stored power")?;
            let (_, power) = contents.swap_remove(pos);
            state.artifact_used_turn.push((artifact.id, state.turn));
            let amount = power.max(0);
            match gain {
                PowerGain::Mana => state.gain_mana(player, amount as u8),
                PowerGain::Life => crate::effects::gain_life_from_artifact(state, player, amount),
            }
        }
        (Equipment::StoreSacrifice, Activation::StorePower { unit_id }) => {
            let ui = state.unit_index(unit_id).ok_or("missing minion")?;
            let power = state.unit_power(&state.units[ui]);
            state.artifact_used_turn.push((artifact.id, state.turn));
            state.units[ui].request_sacrifice();
            state.equipment_rules.stored_sacrifice_power.push((artifact.id, power));
        }
        (Equipment::Purify, Activation::Aim(dir)) => {
            let bearer_id = artifact.carried_by.ok_or("missing bearer")?;
            let bi = state.unit_index(bearer_id).ok_or("missing bearer")?;
            state.units[bi].tapped = true;
            let bearer = state.units[bi];
            crate::artifact_activation::sacrifice(state, artifact)?;
            crate::combat::projectile::queue_purifying_shot(state, player, &bearer, artifact.card, dir);
        }
        (Equipment::PiercingThrow { damage, .. }, Activation::Aim(dir)) => {
            let bearer_id = artifact.carried_by.ok_or("missing bearer")?;
            let bi = state.unit_index(bearer_id).ok_or("missing bearer")?;
            state.units[bi].tapped = true;
            let bearer = state.units[bi];
            crate::combat::projectile::queue_throw(state, player, &bearer, &artifact, damage, dir);
        }
        (Equipment::TeleportAndKill, Activation::Printed { target_unit: Some(target_id), .. }
            | Activation::UnitAt { unit_id: target_id, .. }) => {
            let bearer_id = artifact.carried_by.ok_or("missing bearer")?;
            let bi = state.unit_index(bearer_id).ok_or("missing bearer")?;
            let target_loc = if let Activation::UnitAt { at, .. } = ability {
                at
            } else {
                let ti = state.unit_index(target_id).ok_or("missing target")?;
                Loc { sq: state.units[ti].sq, region: state.units[ti].region }
            };
            state.units[bi].tapped = true;
            if let Some(aslot) = state.artifacts.iter().position(|a| a.id == artifact.id) {
                state.artifacts[aslot].carried_by = None;
                state.artifacts[aslot].sq = target_loc.sq;
                state.artifacts[aslot].region = target_loc.region;
            }
            kill_unit_id(state, target_id);
        }
        (Equipment::ControlHere, Activation::Printed { target_unit: Some(target_id), .. }) => {
            let bearer_id = artifact.carried_by.ok_or("missing bearer")?;
            crate::artifact_activation::sacrifice(state, artifact)?;
            if let Some(ti) = state.unit_index(target_id) {
                if crate::effects::unit_ward_blocks(&mut state.units[ti], player) {
                    return Ok(None);
                }
                let after = state.control_timestamp();
                state.equipment_rules.control_until_bearer_leaves.push((target_id, bearer_id, player, after));
                state.refresh_ongoing_effects();
            }
        }
        (Equipment::LaunchDeadMinion | Equipment::LaunchDiscard,
            Activation::LaunchAt { helper_id, sq: target_sq, cost, index }) => {
            let bearer_id = artifact.carried_by.ok_or("missing bearer")?;
            tap_crew(state, bearer_id, helper_id)?;
            let dmg = match cost {
                LaunchCost::Banish { owner } => {
                    let fee = state.pay_access(player).ok_or("not enough mana for cemetery access")?;
                    let card = crate::catalog::minion_conditions::banish_cemetery_card(state, owner, index, fee)
                        .ok_or("missing dead minion")?;
                    let def = card.def();
                    ((i16::from(def.attack.unwrap_or(0)) + i16::from(def.defence.unwrap_or(0))) / 2).max(0)
                }
                LaunchCost::Discard => {
                    let card = crate::catalog::minion_conditions::discard_hand_card(state, player, index)
                        .ok_or("missing hand card")?;
                    i16::from(card.def().cost.unwrap_or(0))
                }
            };
            let ctx = EffectCtx {
                source_card: artifact.card,
                source_unit: None,
                controller: player,
                sq: artifact.sq,
                region: artifact.region,
                target_unit: None,
                target_sq: Some(target_sq),
            };
            if let Some((_, targets)) = crate::hooks::units_artifacts::location_victims(state, &ctx, false)
                && dmg > 0 && !targets.is_empty()
            {
                let hits = targets.iter().map(|&id| (id, dmg)).collect();
                return Ok(Some(WeaponDamage { ctx, hits }));
            }
        }
        _ => return Err("illegal equipment input"),
    }
    Ok(None)
}

#[test]
fn hand_spell_binding_matches_every_fire_site() {
    for def in crate::generated_cards::CARDS {
        let fire = def.elements.0 & crate::cards::Elements::FIRE != 0 || def.thresholds.fire > 0;
        let expected = (def.card_type == CardType::Site && fire).then_some(crate::cards::named::Fireball);
        assert_eq!(CardId(def.id).fire_site_spell(), expected, "{}", def.name);
    }
}
