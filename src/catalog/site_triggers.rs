//! Implementations for Sites, Auras, and remaining-text cards.
use smallvec::SmallVec;
use crate::generated_rule_permissions::SitePlacement;
use crate::cards::{CardId, CardType, Elements, Rarity};
use crate::catalog::sites_auras::site_active;
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry;
use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, remove_artifact_at};
use crate::effects::{
    EffectCtx, HookKind, ScriptRegistry, TraceHit, summon_token,
};
use crate::engine::{Action, PromptReply, Activation, CardinalDirection, CemeteryCard, HandChoice, SearchPick, SiteTarget};
use crate::generated_cards::{BEAST_MINION_TYPE, FAERIE_MINION_TYPE, UNDEAD_MINION_TYPE};
use crate::grid::{
    Loc, NUM_SQUARES, Region, adjacent_mask, bit, nearby_mask, xy_of,
};
use crate::state::{GameState, PlayerId, Site, Unit};

mod cemetery;
use cemetery::{Piles, Selection};
pub(crate) use cemetery::{Recovery, conjure_broken_artifact};

fn make_ctx(source_card: CardId, controller: PlayerId, source_unit: Option<u16>, sq: u8) -> EffectCtx {
    EffectCtx {
        source_card,
        source_unit,
        controller,
        sq,
        region: Region::Surface,
        target_unit: None,
        target_sq: None,
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum SitePrompt {
    Cemetery {
        source_card: CardId,
        player: PlayerId,
        cost: u8,
        selection: Selection,
    },
    /// A mandatory payment from the physical pile controlled at the time of the hit.
    BanishDeadMinion { source_card: CardId, player: PlayerId, owner: PlayerId },
    /// Enemy chooses a unit to redirect City of Souls site damage to, or None to take it normally.
    CityOfSoulsRedirect {
        card: CardId,
        chooser: PlayerId,
        site_controller: PlayerId,
        amount: i16,
        /// The damage keeps its source and its Lethal when it's redirected.
        source: EffectCtx,
        lethal: bool,
        kind: crate::effects::SiteDamage,
    },
    /// Bonfire: controller may destroy all Weapons and Armor nearby `sq`.
    BonfireDestroy {
        player: PlayerId,
        sq: u8,
    },
    /// Fields of Camlann: `chooser` picks one of their minions to keep; once both pick, kill the rest.
    FieldsOfCamlann {
        chooser: PlayerId,
        second_player: Option<PlayerId>,
        keep_first: Option<u16>,
    },
    /// Forgotten Tomb: search top `count` spells for a minion to discard; bottom the rest.
    ForgottenTomb {
        source_card: CardId,
        player: PlayerId,
        count: u8,
    },
    OrderBottom {
        source_card: CardId,
        player: PlayerId,
        count: u8,
    },
    #[cfg_attr(feature = "ecs-replay", serde(rename = "HillsideChapel"))]
    TapWardNearbyAlly {
        player: PlayerId,
        sq: u8,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "default_ward_price"))]
        mana_cost: u8,
    },
    /// Mudflow: at start of turn, target a nearby site to surface/unburrow all minions there.
    Mudflow {
        player: PlayerId,
        sq: u8,
    },
    /// Mudslide: choose west or east to slide all units at land sites in column `x`.
    Mudslide {
        player: PlayerId,
        col: u8,
    },
    /// Road to Perdition: choose a nearby Evil unit, then +1 or -1 power this turn.
    RoadToPerdition {
        player: PlayerId,
        sq: u8,
        chosen_unit: Option<u16>,
    },
    /// Shrike Orchard: kill target nearby enemy Beast with 2 or less power.
    ShrikeOrchard {
        player: PlayerId,
        sq: u8,
    },
    /// Sold-out Cemetery: the site's controller pushes another Undead here one step.
    SoldOutPush {
        player: PlayerId,
        sq: u8,
        entrant: u16,
    },
    /// Stinging Kelp: deal 1 damage to each minion at target site in this body of water.
    StingingKelp {
        card: CardId,
        player: PlayerId,
        water_mask: u32,
    },
    /// Undertow: choose a unit in this body of water, then an adjacent site in this body of water.
    Undertow {
        player: PlayerId,
        water_mask: u32,
        chosen_unit: Option<u16>,
    },
    /// The controller chooses among equally short routes to the Sanctuary.
    Flee { player: PlayerId, source_card: CardId, dest: Loc },
    /// Troll Bridge: opponent chooses to discard a card or be struck by the originating site.
    TrollBridge {
        chooser: PlayerId,
        unit_id: u16,
        source_card: CardId,
        // Retain the originating site occurrence for replay, even after replacement.
        #[cfg(feature = "ecs-replay")]
        source_sq: u8,
        #[cfg(feature = "ecs-replay")]
        source_entered_at: u32,
        damage: i16,
    },
}

fn site_target(state: &GameState, actor: PlayerId, unit: &Unit) -> bool {
    unit.is_alive()
        && (unit.controller == actor || !unit.stealth)
        && !state.unit_ignores_site_abilities(unit)
        && !crate::catalog::site_modifiers::varmint_warrens_protects(state, unit, actor)
}

fn water_steps<'a>(
    state: &'a GameState, player: PlayerId, unit: &'a Unit, water_mask: u32,
) -> impl Iterator<Item = u8> + 'a {
    crate::movement::site_displacement::push_destinations(state, player, unit, state.terrain_masks())
        .filter(move |&sq| water_mask & bit(sq) != 0)
}

// Original replay frames omitted the price. Keep those frames byte-identical.
#[cfg(feature = "ecs-replay")]
fn default_ward_price(cost: &u8) -> bool {
    *cost == 1
}

fn tap_ward_candidates(
    state: &GameState, player: PlayerId, sq: u8, mana_cost: u8,
) -> impl Iterator<Item = u16> + '_ {
    let affordable = state.available_mana(player) >= u16::from(mana_cost);
    let near = nearby_mask(sq, state.edges_connected());
    state.units.iter().filter_map(move |u| {
        (affordable && !u.is_avatar && u.controller == player
            && u.region != Region::Void && geometry::occupied_squares(u) & near != 0)
            .then_some(u.id)
    })
}

impl AccessPayload for SitePrompt {
    fn source(self, _state: &GameState) -> Option<CardId> {
        match self {
            Self::CityOfSoulsRedirect { card: source_card, .. }
            | Self::Cemetery { source_card, .. }
            | Self::BanishDeadMinion { source_card, .. }
            | Self::Flee { source_card, .. }
            | Self::TrollBridge { source_card, .. }
            | Self::OrderBottom { source_card, .. }
            | Self::ForgottenTomb { source_card, .. } => Some(source_card),
            _ => None,
        }
    }

    fn player(self) -> PlayerId {
        match self {
            Self::CityOfSoulsRedirect { chooser, .. }
            | Self::FieldsOfCamlann { chooser, .. }
            | Self::TrollBridge { chooser, .. } => chooser,
            Self::BanishDeadMinion { player, .. }
            | Self::Cemetery { player, .. }
            | Self::BonfireDestroy { player, .. }
            | Self::Flee { player, .. }
            | Self::ForgottenTomb { player, .. }
            | Self::OrderBottom { player, .. }
            | Self::TapWardNearbyAlly { player, .. }
            | Self::Mudflow { player, .. }
            | Self::Mudslide { player, .. }
            | Self::RoadToPerdition { player, .. }
            | Self::ShrikeOrchard { player, .. }
            | Self::SoldOutPush { player, .. }
            | Self::StingingKelp { player, .. }
            | Self::Undertow { player, .. } => player,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if self.player() != player {
            return;
        }
        match self {
            Self::BanishDeadMinion { owner, .. } => {
                for index in dead_indices(state, owner) {
                    offer(Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) });
                }
            }
            Self::Cemetery { selection, cost, .. } => selection.actions(state, player, cost, offer),
            Self::CityOfSoulsRedirect { .. } => {
                for u in &state.units {
                    offer(Action::ChooseEntity { entity_id: Some(u.id) });
                }
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::BonfireDestroy { .. } => {
                offer(Action::ChoosePayment { pay: true });
                offer(Action::ChoosePayment { pay: false });
            }
            Self::FieldsOfCamlann { .. } => {
                for u in &state.units {
                    if !u.is_avatar && !state.unit_ignores_site_abilities(u) && u.controller == player {
                        offer(Action::ChooseEntity { entity_id: Some(u.id) });
                    }
                }
            }
            Self::ForgottenTomb { count, .. } => {
                let deck = &state.players[usize::from(player)].spellbook;
                let start = deck.len().saturating_sub(usize::from(count));
                // Equivalent decks must issue the same list even if nonmatches
                // or other eligible identities appear in different positions.
                let mut matches: SmallVec<[u16; 8]> = deck[start..].iter()
                    .filter(|card| card.def().cast_type() == CardType::Minion)
                    .map(|card| card.0)
                    .collect();
                matches.sort_unstable();
                for copies in matches.chunk_by(|a, b| a == b) {
                    for occurrence in 0..copies.len() as u8 {
                        let pick = SearchPick::SpellbookOccurrence { card: CardId(copies[0]), occurrence };
                        offer(Action::ChooseFoundCard { card: Some(pick) });
                    }
                }
                offer(Action::ChooseFoundCard { card: None });
            }
            Self::OrderBottom { count, .. } => {
                // A search grants identities, never the cards' original slots.
                let deck = &state.players[usize::from(player)].spellbook;
                let mut cards: SmallVec<[u16; 8]> =
                    deck.iter().rev().take(usize::from(count)).map(|c| c.0).collect();
                cards.sort_unstable();
                cards.dedup();
                for card in cards {
                    offer(Action::ChooseCard { card: Some(CardId(card)) });
                }
            }
            Self::TapWardNearbyAlly { sq, mana_cost, .. } => {
                for id in tap_ward_candidates(state, player, sq, mana_cost) {
                    offer(Action::ChooseEntity { entity_id: Some(id) });
                }
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::Mudflow { sq, .. } => {
                let near = nearby_mask(sq, state.edges_connected());
                for site in state.sites.iter().flatten() {
                    if near & bit(site.sq) != 0 {
                        offer(Action::ChooseSquare { sq: Some(site.sq) });
                    }
                }
            }
            Self::Mudslide { .. } => {
                for direction in [CardinalDirection::West, CardinalDirection::East] {
                    offer(Action::ChooseDirection { direction });
                }
            }
            Self::RoadToPerdition {
                sq,
                chosen_unit: None,
                ..
            } => {
                for u in geometry::units_near_site(state, sq) {
                    if site_target(state, player, u) && state.treats_as_evil(u, player)
                    {
                        offer(Action::ChooseEntity { entity_id: Some(u.id) });
                    }
                }
            }
            Self::RoadToPerdition {
                chosen_unit: Some(unit_id),
                ..
            } => {
                for delta in [1, -1] {
                    offer(Action::ChoosePower { unit_id, delta });
                }
            }
            Self::ShrikeOrchard { sq, .. } => {
                let max_power = state.sites[usize::from(sq)]
                    .and_then(|s| match s.card.site_trigger() {
                        Some(crate::sites::rules::SiteTrigger::OnSummonKillNearbyEnemyBeast {
                            max_power,
                        }) => Some(max_power),
                        _ => None,
                    })
                    .unwrap_or(2);
                for u in geometry::units_near_site(state, sq) {
                    if u.controller != player
                        && site_target(state, player, u)
                        && state.belongs_to(u, BEAST_MINION_TYPE)
                        && state.unit_power(u) <= max_power
                    {
                        offer(Action::ChooseEntity { entity_id: Some(u.id) });
                    }
                }
            }
            Self::StingingKelp { water_mask, .. } => {
                let mut m = water_mask;
                while m != 0 {
                    let target_sq = m.trailing_zeros() as u8;
                    m &= m - 1;
                    offer(Action::ChooseSquare { sq: Some(target_sq) });
                }
            }
            Self::Undertow { water_mask, chosen_unit: None, .. } => {
                for unit in &state.units {
                    if unit.region != Region::Void
                        && geometry::occupied_squares(unit) & water_mask != 0
                        && site_target(state, player, unit)
                        && water_steps(state, player, unit, water_mask).next().is_some()
                    {
                        offer(Action::ChooseEntity { entity_id: Some(unit.id) });
                    }
                }
            }
            Self::Undertow { water_mask, chosen_unit: Some(unit_id), .. } => {
                if let Some(index) = state.unit_index(unit_id) {
                    for sq in water_steps(state, player, &state.units[index], water_mask) {
                        offer(Action::ChooseSquare { sq: Some(sq) });
                    }
                }
            }
            Self::SoldOutPush { sq, entrant, .. } => {
                for (unit, dest) in soldout_pushes(state, player, sq, entrant) {
                    offer(Action::ChooseUnitStep { unit_id: unit, dest });
                }
            }
            Self::Flee { dest, .. } => {
                let unit_id = state.players[usize::from(player)].avatar_unit_id;
                for path in crate::movement::forced::own_shortest_routes(state, unit_id, dest, |_| true) {
                    offer(Action::MoveByPath { unit_id, path, attack: None });
                }
            }
            Self::TrollBridge { .. } => {
                for idx in 0..state.players[usize::from(player)].hand.len() {
                    offer(Action::discard(idx));
                }
                offer(Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    pub permafrost_disabled: Vec<u16>,
    /// Capture the Sanctuary at the threshold crossing, then finish the damage event.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) fleeing: Vec<(PlayerId, CardId, Loc)>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    pub road_to_perdition_mods: Vec<(u16, i16)>,
    #[cfg_attr(feature = "ecs-replay", serde(rename = "dread_thicket_from_sq", skip_serializing_if = "Option::is_none"))]
    pub one_step_origin: Option<(u16, u8)>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub prompt: Option<AccessPrompt<SitePrompt>>,
    // Later hits in a batch must generate choices after earlier payments have compacted the pile.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) deferred: Vec<SitePrompt>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        permafrost_disabled: Vec::new(),
        fleeing: Vec::new(),
        road_to_perdition_mods: Vec::new(),
        one_step_origin: None,
        prompt: None,
        deferred: Vec::new(),
    };
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.permafrost_disabled.is_empty()
            && self.fleeing.is_empty()
            && self.road_to_perdition_mods.is_empty()
            && self.one_step_origin.is_none()
            && self.prompt.is_none()
            && self.deferred.is_empty()
    }

    pub(crate) fn expire_end(&mut self) {
        self.road_to_perdition_mods.clear();
        self.one_step_origin = None;
    }
}

// ---------------------------------------------------------------------------
// Static & Layer Helpers
// ---------------------------------------------------------------------------

pub(crate) fn cemeteries_swapped(state: &GameState) -> bool {
    let count = state
        .sites
        .iter()
        .flatten()
        .filter(|s| {
            s.card.site_trigger() == Some(crate::sites::rules::SiteTrigger::SwapCemeteries)
                && site_active(state, s)
        })
        .count();
    count % 2 == 1
}

pub(crate) fn cemetery_protected_from_opponent(
    state: &GameState,
    physical_owner: PlayerId,
    actor: PlayerId,
) -> bool {
    let logical_owner = if cemeteries_swapped(state) {
        1 - physical_owner
    } else {
        physical_owner
    };
    if logical_owner == actor {
        return false;
    }
    state.sites.iter().flatten().any(|s| {
        matches!(
            s.card.site_trigger(),
            Some(crate::sites::rules::SiteTrigger::ProtectCemetery { earth_threshold })
                if state.thresholds_of(s.controller).earth >= earth_threshold
        )
            && s.controller == logical_owner
            && site_active(state, s)
    })
}

pub(crate) fn banish_instead_of_cemetery(state: &GameState) -> bool {
    state.sites.iter().flatten().any(|s| {
        matches!(
            s.card.site_trigger(),
            Some(crate::sites::rules::SiteTrigger::BanishCemeteryReplacement { fire_threshold })
                if state.thresholds_of(s.controller).fire >= fire_threshold
        )
            && site_active(state, s)
    })
}

pub(crate) fn road_to_perdition_power_bonus(state: &GameState, unit_id: u16) -> i16 {
    state
        .site_triggers
        .road_to_perdition_mods
        .iter()
        .filter(|&&(id, _)| id == unit_id)
        .map(|&(_, d)| d)
        .sum()
}

pub(crate) fn impenetrable_copse_mask(state: &GameState) -> u32 {
    let mut mask = 0;
    for s in state.sites.iter().flatten() {
        if s.card.site_trigger() == Some(crate::sites::rules::SiteTrigger::BlockIncomingProjectiles)
            && site_active(state, s)
        {
            mask |= bit(s.sq);
        }
    }
    mask
}

pub(crate) fn permafrost_mask(state: &GameState) -> u32 {
    let mut mask = 0;
    for s in state.sites.iter().flatten() {
        if s.card.site_trigger() == Some(crate::sites::rules::SiteTrigger::Departure(crate::generated_rule_permissions::Departure::ExpireDisables))
            && site_active(state, s)
        {
            mask |= bit(s.sq);
        }
    }
    mask
}

/// Permafrost makes disable effects on `unit` last until it leaves: they skip their usual end.
pub(crate) fn holds_disable(state: &GameState, unit: &Unit) -> bool {
    holds_disable_in(permafrost_mask(state), unit)
}

pub(crate) fn holds_disable_in(permafrost: u32, unit: &Unit) -> bool {
    unit.region != Region::Void && crate::ecs::geometry::occupied_squares(unit) & permafrost != 0
}

pub(crate) fn first_attack_blocks_defense(state: &mut GameState, attacker: &Unit) -> bool {
    let Some((uid, from_sq)) = state.site_triggers.one_step_origin.take() else {
        return false;
    };
    if uid != attacker.id {
        return false;
    }
    let Some(site) = state.sites[usize::from(from_sq)] else {
        return false;
    };
    if site.card.site_trigger() != Some(crate::sites::rules::SiteTrigger::FirstAttackUndefendable)
        || !site_active(state, &site)
    {
        return false;
    }
    let site = state.sites[usize::from(from_sq)].as_mut().unwrap();
    !std::mem::replace(&mut site.triggered_this_turn, true)
}

fn occupied_entry_blocked(state: &GameState, unit: &Unit, to_sq: u8) -> bool {
    if unit.is_avatar {
        return false;
    }
    let Some(dest) = &state.sites[usize::from(to_sq)] else {
        return false;
    };
    dest.card.site_trigger() == Some(crate::sites::rules::SiteTrigger::BlockGroundEntryIfOccupied)
        && site_active(state, dest)
        && state.units.iter().any(|u| {
            u.id != unit.id
                && !u.is_avatar
                && geometry::occupies(state, u, Loc { sq: to_sq, region: Region::Surface })
        })
}

fn hostile_top_border(state: &GameState, unit: &Unit, from_sq: u8, to_sq: u8) -> bool {
    let (fx, fy) = xy_of(from_sq);
    let (tx, ty) = xy_of(to_sq);
    if fx != tx || fy.abs_diff(ty) != 1 {
        return false;
    }
    // Only the two sites sharing this border can have it as their top edge.
    let (south, north) = if fy < ty { (from_sq, to_sq) } else { (to_sq, from_sq) };
    let enemy = 1 - unit.controller;
    let sq = if enemy == 0 { south } else { north };
    state.sites[usize::from(sq)].as_ref().is_some_and(|site| {
        site.controller == enemy
            && site.card.site_trigger() == Some(crate::sites::rules::SiteTrigger::BlockEnemyTopBorderGround)
            && site_active(state, site)
    })
}

/// Ground crossings include forced movement between site surfaces. Summoning
/// and teleportation validate placement without crossing the intervening edge.
pub(crate) fn surface_entry_blocked(
    state: &GameState, unit: &Unit, from: Loc, to_sq: u8, crosses_edge: bool, airborne: bool,
) -> bool {
    let blocked = endless_fence_blocks_void_entry(state, from.region, to_sq)
        || (from.region == Region::Surface && from.sq != to_sq && !airborne
            && (occupied_entry_blocked(state, unit, to_sq)
                || (crosses_edge && hostile_top_border(state, unit, from.sq, to_sq))));
    blocked && !state.unit_ignores_site_abilities(unit)
}

pub(crate) fn endless_fence_blocks_void_entry(
    state: &GameState,
    from_region: Region,
    to_sq: u8,
) -> bool {
    if from_region != Region::Void {
        return false;
    }
    let terrain = state.terrain_masks();
    let wrap = state.edges_connected();
    state.sites.iter().flatten().any(|s| {
        s.card.site_trigger() == Some(crate::sites::rules::SiteTrigger::BlockVoidEntryOnLandSpan)
            && site_active(state, s)
            && (crate::grid::connected_sites(terrain.land, bit(s.sq), wrap) & bit(to_sq) != 0)
    })
}

fn astral_alcazar_void_squares(state: &GameState, from: Loc, voids: u32) -> u32 {
    if from.region != Region::Void {
        if state.sites[usize::from(from.sq)].is_some_and(|s| {
            s.card.site_trigger() == Some(crate::sites::rules::SiteTrigger::ConnectVoidAdjacency)
                && site_active(state, &s)
        }) {
            return voids;
        }
        return 0;
    }
    let mut mask = 0;
    for s in state.sites.iter().flatten() {
        if s.card.site_trigger() == Some(crate::sites::rules::SiteTrigger::ConnectVoidAdjacency)
            && site_active(state, s)
        {
            mask |= bit(s.sq);
        }
    }
    mask
}

fn secret_tunnel_squares(state: &GameState, player: PlayerId, from: Loc) -> u32 {
    if from.region != Region::Underground {
        return 0;
    }
    let Some(here) = state.sites[usize::from(from.sq)] else {
        return 0;
    };
    if here.is_rubble || here.controller != player {
        return 0;
    }
    let on_tunnel =
        here.card.site_trigger() == Some(crate::sites::rules::SiteTrigger::ConnectBurrowedAlliedSites)
            && site_active(state, &here);
    let mut mask = 0;
    for s in state.sites.iter().flatten() {
        if s.controller == player
            && !s.is_rubble
            && s.sq != from.sq
            && (on_tunnel
                || (s.card.site_trigger()
                    == Some(crate::sites::rules::SiteTrigger::ConnectBurrowedAlliedSites)
                    && site_active(state, s)))
        {
            mask |= bit(s.sq);
        }
    }
    mask
}

/// Whether `unit` can leave an Updraft Ridge within `area` for free.
pub(crate) fn updraft_ridge_in(state: &GameState, unit: &Unit, area: u32) -> bool {
    !unit.is_avatar
        && geometry::squares(area).any(|sq| state.sites[usize::from(sq)].is_some_and(|site| {
            site.card.site_trigger() == Some(crate::sites::rules::SiteTrigger::FreeAirborneDeparture)
                && site_active(state, &site)
        }))
        && state.unit_keywords(unit).has(crate::cards::Keywords::AIRBORNE)
        && !state.unit_ignores_site_abilities(unit)
}

/// Updraft Ridge: an Airborne minion atop it spends no movement on the step away.
pub(crate) fn updraft_ridge_step_is_free(state: &GameState, unit: &Unit, from: Loc, to: Loc) -> bool {
    if from.sq == to.sq || !matches!(from.region, Region::Surface | Region::Void) || geometry::expands(unit) {
        return false;
    }
    if unit.footprint.is_none() {
        return from.region == Region::Surface && updraft_ridge_in(state, unit, bit(from.sq));
    }
    // An oversized unit leaves only the sites its new footprint no longer covers.
    let mut after = *unit;
    geometry::retain_location(&mut after, to);
    after.sq = to.sq;
    let departed = geometry::occupied_squares(unit) & !geometry::occupied_squares(&after);
    updraft_ridge_in(state, unit, departed)
}

pub(crate) fn heirloom_lost_squares(state: &GameState, card: CardId) -> u32 {
    if card.placement() != Some(SitePlacement::ReplaceEliteOrUnique) {
        return 0;
    }
    let mut mask = 0;
    for s in state.sites.iter().flatten() {
        if !s.is_rubble && matches!(s.card.def().rarity, Rarity::Elite | Rarity::Unique) {
            mask |= bit(s.sq);
        }
    }
    mask
}

/// Site abilities supply adjacency. Region transitions and entry rules
/// are the same as for temporary movement links.
pub(crate) fn linked_squares(state: &GameState, unit: &Unit, from: Loc, voids: u32) -> u32 {
    let links = astral_alcazar_void_squares(state, from, voids)
        | secret_tunnel_squares(state, unit.controller, from);
    if links != 0 && state.unit_ignores_site_abilities(unit) { 0 } else { links }
}

// ---------------------------------------------------------------------------
fn can_pay_faerie_tap(state: &GameState, player: PlayerId, sq: u8, unit: &Unit) -> bool {
    unit.controller == player
        && unit.is_alive()
        && state.can_pay_tap_cost(unit)
        && unit.region != Region::Void
        && geometry::occupied_squares(unit) & bit(sq) != 0
        && state.belongs_to(unit, FAERIE_MINION_TYPE)
}

/// Sold-out Cemetery pushes: another Undead at `sq` and each square it can be pushed to.
fn soldout_pushes(
    state: &GameState, controller: PlayerId, sq: u8, entrant: u16,
) -> impl Iterator<Item = (u16, Loc)> + '_ {
    let terrain = state.terrain_masks();
    state.units.iter().filter(move |u| {
        !u.is_avatar
            && u.id != entrant
            && u.region != Region::Void
            && geometry::occupied_squares(u) & bit(sq) != 0
            && u.is_alive() && state.belongs_to(u, UNDEAD_MINION_TYPE)
    }).flat_map(move |u| {
        crate::movement::site_displacement::push_destinations(state, controller, u, terrain)
            .map(move |sq| (u.id, Loc { sq, region: u.region }))
    })
}

fn connected_river_mask(state: &GameState, start_sq: u8) -> u32 {
    let wrap = state.edges_connected();
    let mut visited = bit(start_sq);
    let mut frontier = bit(start_sq);
    while frontier != 0 {
        let sq = frontier.trailing_zeros() as u8;
        frontier &= frontier - 1;
        let mut adj = adjacent_mask(sq, wrap) & !visited;
        while adj != 0 {
            let n = adj.trailing_zeros() as u8;
            adj &= adj - 1;
            if state.sites[usize::from(n)]
                .is_some_and(|s| !s.is_rubble && s.card.has_river_name())
            {
                visited |= bit(n);
                frontier |= bit(n);
            }
        }
    }
    visited
}

// ---------------------------------------------------------------------------
// Activated Abilities (Ignis Rex, Ferryman's Coin, Innsmouth Dock, River Rapids, Wuthering Heights, Fae City)
// ---------------------------------------------------------------------------

fn discard_blast(
    state: &GameState,
    player: PlayerId,
    unit: &Unit,
) -> Result<(u32, i16), &'static str> {
    let Some(crate::sites::rules::MinionPassive::ActivateDiscardFireBlast { damage }) =
        unit.card.minion_passive()
    else {
        return Err("discard ability unavailable");
    };
    if state.active_player != player || unit.controller != player {
        return Err("not discard blast controller's turn");
    }
    if unit.turn_actions & Unit::DISCARD_BLAST != 0 {
        return Err("discard blast already used this turn");
    }
    if unit.is_disabled() || unit.silenced || unit.region == Region::Void {
        return Err("invalid discard blast target");
    }
    let targets = state.terrain_masks().within_steps(unit.region, geometry::occupied_squares(unit), 1);
    Ok((targets, damage))
}

fn blast_payment(card: &CardId) -> bool {
    card.def().elements.0 & Elements::FIRE != 0
}

pub(crate) fn offer_discard_blast(state: &GameState, player: PlayerId, u: &Unit, out: &mut Vec<Action>) {
    let Ok((targets, _)) = discard_blast(state, player, u) else { return };
    for sq in geometry::squares(targets) {
        for (hand_idx, card) in state.players[usize::from(player)].hand.iter().enumerate() {
            if blast_payment(card) {
                out.push(Action::ActivateAbility {
                    source_id: u.id,
                    ability: Activation::DiscardAt { hand_idx, sq },
                });
            }
        }
    }
}

pub(crate) fn offer_abilities(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    if state.active_player == player {
        for unit in &state.units {
            offer_discard_blast(state, player, unit, out);
        }
    }
}

pub(crate) fn visit_site_targets(
    state: &GameState, player: PlayerId, site: &Site, mut emit: impl FnMut(SiteTarget),
) {
    let sq = site.sq;
    let used = site.activated_this_turn;
    match site.card.site_trigger() {
        Some(crate::sites::rules::SiteTrigger::ActivateLureAdjacentMinion)
            if state.active_player == player && site.controller == player && !used =>
        {
            for u in &state.units {
                let steps = crate::movement::site_displacement::lure_steps(state, u, sq);
                if steps.len() == 1 {
                    emit(SiteTarget::Unit(u.id));
                } else {
                    for dest in steps {
                        emit(SiteTarget::Step { unit_id: u.id, dest });
                    }
                }
            }
        }
        Some(crate::sites::rules::SiteTrigger::ActivatePushOnConnectedRivers)
            if state.active_player == player && site.controller == player && !used =>
        {
            let rivers = connected_river_mask(state, sq);
            let terrain = state.terrain_masks();
            for u in &state.units {
                if !u.is_avatar
                    && u.region != Region::Void
                    && !state.unit_ignores_site_abilities(u)
                    && geometry::occupied_squares(u) & rivers != 0
                {
                    for dest_sq in crate::movement::site_displacement::push_destinations(state, player, u, terrain) {
                        emit(SiteTarget::Move { unit_id: u.id, dest: dest_sq });
                    }
                }
            }
        }
        Some(crate::sites::rules::SiteTrigger::ActivateFlyMinionNearby)
            if state.active_player == player && site.controller == player && !used =>
        {
            for u in &state.units {
                if !u.is_avatar && !state.unit_ignores_site_abilities(u) {
                    for dest_sq in crate::movement::site_displacement::fly_destinations(state, site.controller, u, sq) {
                        emit(SiteTarget::Move { unit_id: u.id, dest: dest_sq });
                    }
                }
            }
        }
        Some(crate::sites::rules::SiteTrigger::ActivateTapFaerieShoot { .. }) if site.controller == player => {
            for u in &state.units {
                if can_pay_faerie_tap(state, player, sq, u) {
                    for direction in CardinalDirection::ALL {
                        emit(SiteTarget::Aim { unit_id: u.id, direction });
                    }
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn activate_ability<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
    hand_idx: usize,
    sq: u8,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let idx = state.unit_index(source_id).ok_or("discard ability unavailable")?;
    let source = &state.units[idx];
    let (targets, damage) = discard_blast(state, player, source)?;
    if usize::from(sq) >= NUM_SQUARES || targets & bit(sq) == 0 {
        return Err("invalid discard blast target");
    }
    let card = state.players[usize::from(player)]
        .hand
        .get(hand_idx)
        .copied()
        .filter(blast_payment)
        .ok_or("missing fire card to discard")?;
    let ctx = EffectCtx {
        source_card: source.card,
        source_unit: Some(source_id),
        controller: player,
        sq: source.sq,
        region: source.region,
        target_unit: None,
        target_sq: Some(sq),
    };
    state.units[idx].turn_actions |= Unit::DISCARD_BLAST;
    state.players[usize::from(player)].remove_hand_card(hand_idx);
    state.put_in_cemetery(player, card);
    if TRACE {
        trace.push(TraceHit {
            card: ctx.source_card,
            controller: player,
            hook_kind: HookKind::Activate,
        });
    }
    use crate::damage::scripted::{self, Return};
    let Some((_, victims)) = crate::hooks::units_artifacts::location_victims(state, &ctx, false) else {
        crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
        return Ok(());
    };
    scripted::start_effect::<TRACE, R>(
        state, ctx, victims.iter().map(|&id| (id, damage)), Return::Settlement, registry, trace,
    );
    Ok(())
}

pub(crate) fn activate_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, site: Site, target: SiteTarget,
    registry: &R, trace: &mut Vec<TraceHit>,
) -> Result<bool, &'static str> {
    use crate::sites::rules::SiteTrigger::*;
    let Some(rule) = site.card.site_trigger() else { return Ok(false); };
    let mut legal = false;
    visit_site_targets(state, player, &site, |choice| legal |= choice == target);
    if !legal { return Ok(false); }

    let sq = site.sq;
    if !matches!(rule, ActivateTapFaerieShoot { .. }) {
        state.sites[usize::from(sq)].as_mut().expect("validated site").activated_this_turn = true;
    }
    if TRACE {
        trace.push(TraceHit { card: site.card, controller: player, hook_kind: HookKind::Activate });
    }
    match (rule, target) {
        (ActivateLureAdjacentMinion, SiteTarget::Unit(unit_id) | SiteTarget::Step { unit_id, .. }) => {
            use crate::movement::forced::{ForcedMovement, Leg, Tail};
            let dest = if let SiteTarget::Step { dest, .. } = target {
                dest
            } else {
                let slot = state.unit_index(unit_id).expect("validated lure target");
                crate::movement::site_displacement::lure_steps(state, &state.units[slot], sq)[0]
            };
            let leg = Leg::along(state, unit_id, &[dest]).map(Leg::lure);
            ForcedMovement::new(player, leg, Tail::None).run::<TRACE, R>(state, registry, trace);
        }
        (ActivatePushOnConnectedRivers, SiteTarget::Move { unit_id, dest }) => {
            crate::movement::site_displacement::push_unit::<TRACE, R>(state, player, unit_id, dest, registry, trace);
        }
        (ActivateFlyMinionNearby, SiteTarget::Move { unit_id, dest }) => {
            crate::movement::site_displacement::fly_unit::<TRACE, R>(state, unit_id, dest, registry, trace);
        }
        (ActivateTapFaerieShoot { damage }, SiteTarget::Aim { unit_id, direction }) => {
            let ui = state.unit_index(unit_id).expect("validated site shooter");
            state.units[ui].tapped = true;
            state.units[ui].begin_interaction();
            crate::combat::projectile::shoot_site_projectile::<TRACE, R>(
                state, player, &site, direction, damage, registry, trace,
            );
        }
        _ => unreachable!("site trigger generated a different target"),
    }
    Ok(true)
}

pub(crate) fn start_ferryman_banish(state: &mut GameState, player: PlayerId, slot: usize) -> Result<(), &'static str> {
    let source_card = state.artifacts[slot].card;
    remove_artifact_at(
        state,
        slot,
        ArtifactDestination::Banished,
        ArtifactOrder::KeepOrder,
    )
    .map_err(|_| "failed to banish Ferryman's Coin")?;
    Selection::Banish { piles: Piles::Any, remaining: 3 }.begin(state, source_card, player);
    Ok(())
}

// ---------------------------------------------------------------------------
// Prompt Management & Resolution
// ---------------------------------------------------------------------------

fn dead_indices(state: &GameState, owner: PlayerId) -> impl Iterator<Item = usize> + '_ {
    state.players[usize::from(owner)].cemetery.iter().enumerate()
        .filter(|(_, card)| card.def().cast_type() == CardType::Minion)
        .map(|(index, _)| index)
}

pub(crate) fn prevent_with_dead_minion(state: &mut GameState, source_card: CardId, player: PlayerId) -> bool {
    let owner = state.effective_cemetery_owner(player);
    let owed = state.site_triggers.prompt.iter().map(AccessPrompt::payload)
        .chain(state.site_triggers.deferred.iter().copied())
        .filter(|prompt| matches!(prompt, SitePrompt::BanishDeadMinion { owner: pile, .. } if *pile == owner))
        .count();
    if dead_indices(state, owner).nth(owed).is_none() {
        return false;
    }
    open_prompt(state, SitePrompt::BanishDeadMinion { source_card, player, owner });
    true
}

fn begin_prompt(state: &mut GameState, prompt: SitePrompt) {
    if let SitePrompt::BanishDeadMinion { owner, .. } = prompt {
        let forced = {
            let mut eligible = dead_indices(state, owner);
            let Some(first) = eligible.next() else { return };
            eligible.next().is_none().then_some(first)
        };
        if let Some(first) = forced {
            crate::catalog::minion_conditions::banish_cemetery_card(state, owner, first);
            return;
        }
    }
    state.site_triggers.prompt = AccessPrompt::new_if(state, prompt, |offers| !offers.is_empty());
}

pub(crate) fn open_prompt(state: &mut GameState, prompt: SitePrompt) {
    if state.site_triggers.prompt.is_some() {
        state.site_triggers.deferred.push(prompt);
    } else {
        begin_prompt(state, prompt);
    }
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let payload = state
        .site_triggers
        .prompt
        .as_ref()
        .ok_or("no effect choice pending")?
        .payload();
    AccessPrompt::complete(&mut state.site_triggers.prompt, player, action, "invalid effect choice")?;

    resolve_reply::<TRACE, R>(state, payload, action, registry, trace)?;
    while state.site_triggers.prompt.is_none() && !state.site_triggers.deferred.is_empty() {
        let next = state.site_triggers.deferred.remove(0);
        begin_prompt(state, next);
    }
    Ok(())
}

fn order_bottom(state: &mut GameState, source_card: CardId, player: PlayerId, count: u8) {
    if !crate::search::bottom_if_unambiguous(&mut state.players[usize::from(player)], count) {
        open_prompt(state, SitePrompt::OrderBottom { source_card, player, count });
    }
}

pub(crate) fn resolve_reply<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    payload: SitePrompt,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    use crate::damage::scripted::{self, Return};
    match (payload, action) {
        (SitePrompt::Flee { player, dest, .. }, Action::MoveByPath { path, .. }) => {
            flee::<TRACE, R>(state, player, dest, path, registry, trace);
        }
        (SitePrompt::BanishDeadMinion { owner, .. }, Action::ChooseCemeteryCard { card: Some(payment) }) => {
            crate::catalog::minion_conditions::banish_cemetery_card(state, owner, payment.index);
        }
        (
            SitePrompt::Cemetery {
                source_card,
                player,
                selection,
                cost,
            },
            choice,
        ) => {
            selection.respond(
                state,
                source_card,
                cost,
                PromptReply::<TRACE, R> {
                    player,
                    action: choice,
                    registry,
                    trace,
                },
            )?;
        }
        (
            SitePrompt::CityOfSoulsRedirect {
                site_controller,
                amount,
                source,
                lethal,
                kind,
                ..
            },
            Action::ChooseEntity { entity_id },
        ) => {
            if let Some(unit_id) = entity_id {
                crate::damage::scripted::redirect_site::<TRACE, R>(
                    state, source, kind, lethal, (unit_id, amount), registry, trace,
                );
            } else if !source.avatar_is_protected(state, site_controller) {
                crate::effects::lose_avatar_life(state, site_controller, amount);
            }
        }
        (SitePrompt::BonfireDestroy { player, sq }, Action::ChoosePayment { pay: true }) => {
            let near = nearby_mask(sq, state.edges_connected());
            let mut i = state.artifacts.len();
            while i > 0 {
                i -= 1;
                let a = state.artifacts[i];
                if near & bit(a.sq) != 0 && a.card.is_weapon_or_armor() {
                    let _ = remove_artifact_at(
                        state,
                        i,
                        ArtifactDestination::Cemetery,
                        ArtifactOrder::KeepOrder,
                    );
                }
            }
            let _ = player;
        }
        (SitePrompt::BonfireDestroy { .. }, _) => {}
        (
            SitePrompt::FieldsOfCamlann {
                second_player,
                keep_first,
                ..
            },
            Action::ChooseEntity { entity_id: Some(uid) },
        ) => {
            if let Some(next_p) = second_player {
                let next_count = state
                    .units
                    .iter()
                    .filter(|u| !u.is_avatar && !state.unit_ignores_site_abilities(u) && u.controller == next_p)
                    .count();
                if next_count > 1 {
                    open_prompt(
                        state,
                        SitePrompt::FieldsOfCamlann {
                            chooser: next_p,
                            second_player: None,
                            keep_first: Some(uid),
                        },
                    );
                } else {
                    let keep_second = state
                        .units
                        .iter()
                        .find(|u| !u.is_avatar && !state.unit_ignores_site_abilities(u) && u.controller == next_p)
                        .map(|u| u.id);
                    kill_all_except::<TRACE, R>(state, &[Some(uid), keep_second], registry, trace);
                }
            } else {
                kill_all_except::<TRACE, R>(state, &[keep_first, Some(uid)], registry, trace);
            }
        }
        (SitePrompt::ForgottenTomb { source_card, player, count }, Action::ChooseFoundCard { card }) => {
            let deck = &mut state.players[usize::from(player)].spellbook;
            let start = deck.len().saturating_sub(usize::from(count));
            let mut left = (deck.len() - start) as u8;
            if let Some(SearchPick::SpellbookOccurrence { card, occurrence }) = card {
                let index = (start..deck.len()).filter(|&i| deck[i] == card)
                    .nth(usize::from(occurrence)).ok_or("missing searched spell")?;
                let discarded = deck.remove(index);
                state.put_in_cemetery(player, discarded);
                left -= 1;
            }
            order_bottom(state, source_card, player, left);
        }
        (SitePrompt::OrderBottom { source_card, player, count }, Action::ChooseCard { card: Some(card) }) => {
            let deck = &mut state.players[usize::from(player)].spellbook;
            let start = deck.len().checked_sub(usize::from(count)).ok_or("missing searched spells")?;
            let index = (start..deck.len()).find(|&i| deck[i] == card).ok_or("missing searched spell")?;
            let chosen = deck.remove(index);
            deck.insert(0, chosen);
            order_bottom(state, source_card, player, count - 1);
        }
        (SitePrompt::TapWardNearbyAlly { player, mana_cost, .. }, Action::ChooseEntity { entity_id: source }) => {
            if let Some(uid) = source
                && let Some(ui) = state.unit_index(uid)
                && state.pay_mana(player, mana_cost)
            {
                state.units[ui].tapped = true;
                state.grant_ward_at(ui);
            }
        }
        (
            SitePrompt::Mudflow { player, .. },
            Action::ChooseSquare { sq: Some(target_sq) },
        ) => {
            if crate::catalog::targeted_magic::site_ward_blocks(state, player, target_sq) {
                return Ok(());
            }
            let region = if state.terrain_masks().water & bit(target_sq) != 0 {
                Region::Underwater
            } else {
                Region::Underground
            };
            let from = Loc { sq: target_sq, region };
            crate::movement::subsurface::Raise::Site.at::<TRACE, R>(state, player, from, registry, trace);
        }
        (
            SitePrompt::SoldOutPush { player, .. },
            Action::ChooseUnitStep { unit_id: unit, dest: Loc { sq: dest, .. } },
        ) => {
            crate::movement::site_displacement::push_unit::<TRACE, R>(state, player, unit, dest, registry, trace);
        }
        (
            SitePrompt::Mudslide { player, col },
            Action::ChooseDirection { direction },
        ) => {
            crate::movement::site_displacement::slide_column::<TRACE, R>(
                state, player, col, direction == CardinalDirection::East, registry, trace,
            );
        }
        (
            SitePrompt::RoadToPerdition {
                player,
                sq,
                chosen_unit: None,
            },
            Action::ChooseEntity { entity_id: source },
        ) => {
            if let Some(uid) = source
                && let Some(index) = state.unit_index(uid)
            {
                if crate::effects::unit_ward_blocks(&mut state.units[index], player) {
                    return Ok(());
                }
                open_prompt(
                    state,
                    SitePrompt::RoadToPerdition {
                        player,
                        sq,
                        chosen_unit: Some(uid),
                    },
                );
            }
        }
        (
            SitePrompt::RoadToPerdition {
                chosen_unit: Some(uid),
                ..
            },
            Action::ChoosePower { delta, .. },
        ) => {
            if state.unit_index(uid).is_some_and(|index| !state.unit_cannot_be_modified(&state.units[index])) {
                state.site_triggers.road_to_perdition_mods.push((uid, delta));
            }
        }
        (SitePrompt::ShrikeOrchard { player, .. }, Action::ChooseEntity { entity_id: Some(uid) }) => {
            // A site has no unit ID to credit with the kill.
            if let Some(slot) = state.unit_index(uid)
                && !crate::effects::unit_ward_blocks(&mut state.units[slot], player)
            {
                crate::effects::kill_unit_id(state, uid);
            }
        }
        (
            SitePrompt::StingingKelp { card, player, .. },
            Action::ChooseSquare { sq: Some(target_sq) },
        ) => {
            if crate::catalog::targeted_magic::site_ward_blocks(state, player, target_sq) {
                return Ok(());
            }
            let victims: Vec<(u16, i16)> = state
                .units
                .iter()
                .filter(|u| {
                    !u.is_avatar
                        && u.region != Region::Void
                        && geometry::occupied_squares(u) & bit(target_sq) != 0
                })
                .map(|u| (u.id, 1))
                .collect();
            scripted::start_card::<TRACE, R>(state, card, victims, Return::Settlement, registry, trace);
        }
        (
            SitePrompt::Undertow {
                player,
                water_mask,
                chosen_unit: None,
            },
            Action::ChooseEntity { entity_id: source },
        ) => {
            if let Some(uid) = source
                && let Some(index) = state.unit_index(uid)
                && !crate::effects::unit_ward_blocks(&mut state.units[index], player)
            {
                open_prompt(
                    state,
                    SitePrompt::Undertow {
                        player,
                        water_mask,
                        chosen_unit: Some(uid),
                    },
                );
            }
        }
        (
            SitePrompt::Undertow {
                player,
                chosen_unit: Some(uid),
                ..
            },
            Action::ChooseSquare { sq: Some(dest_sq) },
        ) => {
            crate::movement::site_displacement::push_unit::<TRACE, R>(state, player, uid, dest_sq, registry, trace);
        }
        (SitePrompt::Undertow { .. }, _) => {}
        (
            SitePrompt::TrollBridge {
                chooser,
                unit_id,
                source_card,
                damage,
                ..
            },
            Action::ChooseHandCard { choice },
        ) => match choice {
            HandChoice::Discard { hand_idx } => {
                let card = state.players[usize::from(chooser)].remove_hand_card(hand_idx);
                state.put_in_cemetery(chooser, card);
            }
            HandChoice::DeclineDiscard => scripted::start_card::<TRACE, R>(
                state, source_card, [(unit_id, damage)], Return::Settlement, registry, trace,
            ),
            _ => unreachable!("validated hand reply"),
        },
        _ => {}
    }

    Ok(())
}

fn kill_all_except<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    keep: &[Option<u16>],
    _registry: &R,
    _trace: &mut Vec<TraceHit>,
) {
    let victims: Vec<u16> = state
        .units
        .iter()
        .filter(|u| !u.is_avatar && !state.unit_ignores_site_abilities(u) && !keep.contains(&Some(u.id)))
        .map(|u| u.id)
        .collect();
    for uid in victims {
        crate::effects::kill_unit_id(state, uid);
    }
}

// ---------------------------------------------------------------------------
// Triggered Hooks (Genesis, Site Damage, Entry, Leave, Drown, Death's Door, Start of Turn)
// ---------------------------------------------------------------------------

pub(crate) fn resolve_site_genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    site: Site,
    controller: PlayerId,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let record = |trace: &mut Vec<TraceHit>| {
        if TRACE {
            trace.push(TraceHit {
                card: site.card,
                controller,
                hook_kind: HookKind::Genesis,
            });
        }
    };
    let sq = site.sq;
    let wrap = state.edges_connected();
    let th = state.thresholds_of(controller);

    if site.card.site_modifier_genesis()
        == Some(crate::sites::rules::SiteModifierGenesis::EnterDeathsDoorAndSummonDead)
    {
        Selection::Summon { sq }.begin(state, site.card, controller);
        return true;
    }

    match site.card.site_trigger_genesis() {
        Some(crate::sites::rules::SiteTriggerGenesis::MayDestroyNearbyEquipment) => {
            record(trace);
            let near = nearby_mask(sq, wrap);
            if state
                .artifacts
                .iter()
                .any(|a| near & bit(a.sq) != 0 && a.card.is_weapon_or_armor())
            {
                open_prompt(
                    state,
                    SitePrompt::BonfireDestroy {
                        player: controller,
                        sq,
                    },
                );
            }
            true
        }
        Some(crate::sites::rules::SiteTriggerGenesis::KeepOneMinionEach { fire_threshold }) => {
            record(trace);
            if th.fire >= fire_threshold {
                let first = 1 - state.active_player;
                let second = state.active_player;
                let c1 = state
                    .units
                    .iter()
                    .filter(|u| !u.is_avatar && !state.unit_ignores_site_abilities(u) && u.controller == first)
                    .count();
                let c2 = state
                    .units
                    .iter()
                    .filter(|u| !u.is_avatar && !state.unit_ignores_site_abilities(u) && u.controller == second)
                    .count();
                if c1 > 1 {
                    open_prompt(
                        state,
                        SitePrompt::FieldsOfCamlann {
                            chooser: first,
                            second_player: Some(second),
                            keep_first: None,
                        },
                    );
                } else if c2 > 1 {
                    let keep_first = state
                        .units
                        .iter()
                        .find(|u| !u.is_avatar && !state.unit_ignores_site_abilities(u) && u.controller == first)
                        .map(|u| u.id);
                    open_prompt(
                        state,
                        SitePrompt::FieldsOfCamlann {
                            chooser: second,
                            second_player: None,
                            keep_first,
                        },
                    );
                }
            }
            true
        }
        Some(crate::sites::rules::SiteTriggerGenesis::SearchTopDiscardMinion { look_count }) => {
            record(trace);
            let count = crate::search::searchable_top(state, controller, controller, usize::from(look_count)) as u8;
            if count > 0 {
                open_prompt(
                    state,
                    SitePrompt::ForgottenTomb {
                        source_card: site.card,
                        player: controller,
                        count,
                    },
                );
            }
            true
        }
        Some(crate::sites::rules::SiteTriggerGenesis::BanishFromOneCemetery { max_count }) => {
            record(trace);
            Selection::Banish { piles: Piles::ChooseOne, remaining: max_count }.begin(state, site.card, controller);
            true
        }
        Some(crate::sites::rules::SiteTriggerGenesis::MayPayTapWardNearbyAlly { mana_cost }) => {
            record(trace);
            if tap_ward_candidates(state, controller, sq, mana_cost).next().is_some() {
                open_prompt(state, SitePrompt::TapWardNearbyAlly { player: controller, sq, mana_cost });
            }
            true
        }
        Some(crate::sites::rules::SiteTriggerGenesis::RevealOpponentsHand) => {
            record(trace);
            state.players[usize::from(1 - controller)].show_hand_to_opponent();
            true
        }
        Some(crate::sites::rules::SiteTriggerGenesis::SlideColumnLandUnits) => {
            record(trace);
            let (col, _) = xy_of(sq);
            open_prompt(
                state,
                SitePrompt::Mudslide {
                    player: controller,
                    col: col as u8,
                },
            );
            true
        }
        Some(crate::sites::rules::SiteTriggerGenesis::ModifyNearbyEvilPowerThisTurn) => {
            record(trace);
            open_prompt(state, SitePrompt::RoadToPerdition { player: controller, sq, chosen_unit: None });
            true
        }
        Some(crate::sites::rules::SiteTriggerGenesis::BanishIdenticalPairToDraw) => {
            record(trace);
            Selection::IdenticalSpells.begin(state, site.card, controller);
            true
        }
        Some(crate::sites::rules::SiteTriggerGenesis::DamageMinionsAtWaterBodySite) => {
            record(trace);
            let terrain = state.terrain_masks();
            let water_mask = crate::grid::connected_sites(terrain.water, bit(sq), wrap);
            if water_mask != 0 {
                open_prompt(
                    state,
                    SitePrompt::StingingKelp {
                        card: site.card,
                        player: controller,
                        water_mask,
                    },
                );
            }
            true
        }
        Some(crate::sites::rules::SiteTriggerGenesis::MoveUnitInWaterBody) => {
            record(trace);
            let terrain = state.terrain_masks();
            let water_mask = crate::grid::connected_sites(terrain.water, bit(sq), wrap);
            open_prompt(state, SitePrompt::Undertow { player: controller, water_mask, chosen_unit: None });
            true
        }
        None => false,
    }
}

pub(crate) fn on_site_damaged(
    state: &mut GameState, sq: u8, amount: i16, source: &EffectCtx, kind: crate::effects::SiteDamage,
) -> bool {
    let Some(site) = state.sites[usize::from(sq)].filter(|s| site_active(state, s)) else {
        return false;
    };
    if !matches!(
        site.card.site_modifier(),
        Some(crate::sites::rules::SiteModifier::ThresholdBonusMana {
            element,
            drawback: crate::sites::rules::SiteDrawback::RedirectDamageToUnit,
            ..
        }) if state.thresholds_of(site.controller).requires(element)
    ) {
        return false;
    }
    let lethal = source.damage_unit_source(state).is_some_and(|unit| unit.is_lethal(state));
    open_prompt(
        state,
        SitePrompt::CityOfSoulsRedirect {
            card: site.card,
            chooser: 1 - site.controller,
            site_controller: site.controller,
            amount,
            source: *source,
            lethal,
            kind,
        },
    );
    true
}

/// A step runs the carrier callback first. Passengers move with it, even
/// when they do not receive an individual movement callback.
pub(crate) fn lone_step_enemy(state: &GameState, mover: &Unit, sq: u8) -> Option<u16> {
    let site = state.sites[usize::from(sq)]?;
    if !matches!(
        site.card.site_trigger(),
        Some(crate::sites::rules::SiteTrigger::FirstLoneEnemyDiscardOrStrike { .. })
    ) || mover.carried_by.is_some() {
        return None;
    }
    let mut enemies = state.units.iter().filter(|unit| {
        if unit.controller == site.controller || geometry::occupied_squares(unit) & bit(sq) == 0 {
            return false;
        }
        let mut current = *unit;
        while current.id != mover.id {
            let Some(slot) = current.carried_by.and_then(|id| state.unit_index(id)) else {
                return false;
            };
            current = &state.units[slot];
        }
        true
    });
    let first = enemies.next()?;
    enemies.next().is_none().then_some(first.id)
}

pub(crate) fn summon_target(site: Site) -> Option<SitePrompt> {
    matches!(site.card.site_trigger(), Some(crate::sites::rules::SiteTrigger::OnSummonKillNearbyEnemyBeast { .. }))
        .then_some(SitePrompt::ShrikeOrchard { player: site.controller, sq: site.sq })
}

pub(crate) fn on_minion_entered_site(
    state: &mut GameState,
    unit_id: u16,
    sq: u8,
    summoned: bool,
    lone: Option<u16>,
) -> bool {
    let Some(site) = state.sites[usize::from(sq)].filter(|s| site_active(state, s)) else {
        return false;
    };
    let Some(unit_idx) = state.unit_index(unit_id) else {
        return false;
    };
    let unit = state.units[unit_idx];
    if let Some(crate::sites::rules::SiteTrigger::FirstLoneEnemyDiscardOrStrike { damage }) =
        site.card.site_trigger()
    {
        let Some(entrant) = lone.and_then(|id| state.unit_index(id)).map(|slot| state.units[slot]) else {
            return false;
        };
        if entrant.controller == site.controller
            || state.unit_ignores_site_abilities(&entrant)
            || site.triggered_this_turn
        {
            return false;
        }
        state.sites[usize::from(sq)].as_mut().unwrap().triggered_this_turn = true;
        open_prompt(
            state,
            SitePrompt::TrollBridge {
                chooser: entrant.controller,
                unit_id: entrant.id,
                source_card: site.card,
                #[cfg(feature = "ecs-replay")]
                source_sq: sq,
                #[cfg(feature = "ecs-replay")]
                source_entered_at: site.entered_at,
                damage,
            },
        );
        return true;
    }
    if unit.is_avatar {
        return false;
    }
    let player = site.controller;
    use crate::sites::rules::SiteTrigger;
    let prompt = match site.card.site_trigger() {
        Some(SiteTrigger::OnSummonKillNearbyEnemyBeast { .. }) if summoned && unit.controller == player => {
            SitePrompt::ShrikeOrchard { player, sq }
        }
        Some(SiteTrigger::OnUndeadEntryPushAnotherOneStep) if state.belongs_to(&unit, UNDEAD_MINION_TYPE) => {
            SitePrompt::SoldOutPush { player, sq, entrant: unit_id }
        }
        _ => return false,
    };
    ask_on_entry(state, prompt)
}

/// Shrike Orchard and Sold-out Cemetery still act when their entrant died before they could.
pub(crate) fn act_without_entrant(state: &mut GameState, site: Site, entrant: u16) {
    use crate::sites::rules::SiteTrigger;
    let (player, sq) = (site.controller, site.sq);
    let prompt = match site.card.site_trigger() {
        Some(SiteTrigger::OnSummonKillNearbyEnemyBeast { .. }) => SitePrompt::ShrikeOrchard { player, sq },
        Some(SiteTrigger::OnUndeadEntryPushAnotherOneStep) => SitePrompt::SoldOutPush { player, sq, entrant },
        _ => return,
    };
    if site_active(state, &site) {
        ask_on_entry(state, prompt);
    }
}

fn ask_on_entry(state: &mut GameState, prompt: SitePrompt) -> bool {
    let Some(choice) = AccessPrompt::new_if(state, prompt, |actions| !actions.is_empty()) else {
        return false;
    };
    if state.site_triggers.prompt.is_some() {
        state.site_triggers.deferred.push(prompt);
    } else {
        state.site_triggers.prompt = Some(choice);
    }
    true
}

/// A committed placement invalidates only portions no longer covered. Resolve
/// against the final footprint, including rotations and transported passengers.
pub(crate) fn settle_departure(state: &mut GameState, id: u16, old: u32) {
    let Some(index) = state.unit_index(id) else { return };
    let unit = &state.units[index];
    if unit.is_avatar { return; }
    let occupied = if unit.region == Region::Void { 0 } else { crate::ecs::geometry::occupied_squares(unit) };
    for sq in crate::ecs::geometry::squares(old & !occupied) {
        on_minion_left_site(state, id, sq);
    }
}

fn on_minion_left_site(state: &mut GameState, unit_id: u16, from_sq: u8) {
    let Some(idx) = state.unit_index(unit_id) else {
        return;
    };
    if state.units[idx].is_avatar {
        return;
    }
    let Some(site) = state.sites[usize::from(from_sq)].filter(|s| site_active(state, s)) else {
        return;
    };
    match site.card.site_trigger() {
        Some(crate::sites::rules::SiteTrigger::Departure(crate::generated_rule_permissions::Departure::TransferWard)) if site.ward => {
            if state.grant_ward_at(idx) {
                state.sites[usize::from(from_sq)].as_mut().unwrap().ward = false;
            }
        }
        Some(crate::sites::rules::SiteTrigger::Departure(crate::generated_rule_permissions::Departure::ExpireDisables)) => {
            state.units[idx].disabled = false;
            state.units[idx].wake();
            state.units[idx].disable_until_start = None;
        }
        _ => {}
    }
}

pub(crate) fn on_minion_drowned(state: &mut GameState, drowned_controller: PlayerId, sq: u8) {
    let wrap = state.edges_connected();
    let near = nearby_mask(sq, wrap);
    let summons: Vec<_> = state.sites.iter().flatten().filter_map(|site| {
        let crate::sites::rules::SiteTrigger::SummonOnNearbyEnemyDrown(token) = site.card.site_trigger()? else {
            return None;
        };
        (site_active(state, site) && site.controller != drowned_controller && near & bit(site.sq) != 0)
            .then_some((site.controller, token))
    }).collect();
    for (controller, token) in summons {
        summon_token(state, token, controller, sq, Region::Surface);
    }
}

pub(crate) fn on_avatar_deaths_door(state: &mut GameState, player: PlayerId) {
    let sanctuary = state.sites.iter().flatten().find(|s| {
        matches!(
            s.card.site_trigger(),
            Some(crate::sites::rules::SiteTrigger::DeathsDoorFleeHereWithWard { earth_threshold })
                if state.thresholds_of(player).earth >= earth_threshold
        )
            && s.controller == player
            && site_active(state, s)
    }).map(|s| (s.card, s.sq));
    if let Some((card, sq)) = sanctuary {
        state.site_triggers.fleeing.push((player, card, Loc { sq, region: Region::Surface }));
    }
}

/// Mount Ussar Sanctuary FAQ and Codex, Moving to a Specific Location.
/// Only run a walk once the event that caused the life loss has settled.
pub(crate) fn resume_fleeing<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
) {
    while !state.site_triggers.fleeing.is_empty() && state.phase != crate::state::Phase::Over
        && state.death_flow.is_none() && !state.has_pending_response()
    {
        let (player, source_card, dest) = state.site_triggers.fleeing.remove(0);
        let avatar = state.players[usize::from(player)].avatar_unit_id;
        let routes = crate::movement::forced::own_shortest_routes(state, avatar, dest, |_| true);
        match routes.as_slice() {
            [] => {}
            &[path] => flee::<TRACE, R>(state, player, dest, path, registry, trace),
            _ => open_prompt(state, SitePrompt::Flee { player, source_card, dest }),
        }
    }
}

fn flee<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, dest: Loc, path: crate::movement::MovePath,
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    use crate::movement::forced::{ForcedMovement, Leg, Tail};
    let id = state.players[usize::from(player)].avatar_unit_id;
    let leg = Leg { id, dest, path: Some(path), own_step: true };
    ForcedMovement::new(player, [leg], Tail::WardOnArrival { id }).run::<TRACE, R>(state, registry, trace);
}

/// The source itself is a legal nearby site even if all other squares are void.
pub(crate) fn start_prompt(state: &GameState, site: Site) -> Option<SitePrompt> {
    if site.controller != state.active_player || !site_active(state, &site) {
        return None;
    }
    match site.card.site_trigger()? {
        crate::sites::rules::SiteTrigger::StartOfTurnRevealNearbyMinions => {
            Some(SitePrompt::Mudflow { player: site.controller, sq: site.sq })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tap_and_ward_uses_the_same_price_for_the_offer_and_payment() {
        use crate::cards::card_by_name;
        use crate::engine::{DeckSpec, create_game_with_first};
        let deck = || DeckSpec {
            avatar: card_by_name("Sorcerer").unwrap(),
            atlas: vec![], spellbook: vec![], collection: vec![],
        };
        let mut state = create_game_with_first([deck(), deck()], 1, 0);
        state.phase = crate::state::Phase::Main;
        state.sites[7] = Some(Site::played(card_by_name("Valley").unwrap(), 0, 7));
        let ally = crate::effects::summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
        let prompt = SitePrompt::TapWardNearbyAlly { player: 0, sq: 7, mana_cost: 2 };
        let choose = Action::ChooseEntity { entity_id: Some(ally) };
        let mut offers = vec![];
        prompt.actions(&state, 0, |action| offers.push(action));
        assert_eq!(offers, [Action::ChooseEntity { entity_id: None }]);
        state.gain_mana(0, 2);
        let before = state.available_mana(0);
        open_prompt(&mut state, prompt);
        respond(&mut state, PromptReply::<false, _> {
            player: 0, action: choose, registry: &crate::StaticScriptRegistry::build(), trace: &mut vec![],
        }).unwrap();
        assert_eq!(state.available_mana(0), before - 2);
        let unit = &state.units[state.unit_index(ally).unwrap()];
        assert!(unit.tapped && unit.ward);
    }

    #[cfg(feature = "ecs-replay")]
    #[test]
    fn tap_and_ward_replays_preserve_old_frames_and_record_other_prices() {
        let frame = |mana_cost| serde_json::to_string(
            &SitePrompt::TapWardNearbyAlly { player: 0, sq: 7, mana_cost }
        ).unwrap();
        assert_eq!(frame(1), r#"{"variant":"HillsideChapel","fields":{"player":0,"sq":7}}"#);
        assert_eq!(frame(2), r#"{"variant":"HillsideChapel","fields":{"player":0,"sq":7,"mana_cost":2}}"#);
    }
}
