use crate::cards::{CardId, CardType, Keywords, Rarity};
use crate::casting::destination_grant::PriceEffect;
use crate::effects::summon_entry_bans;
use crate::engine::{Action, CastSource, CastTarget, MinionCost};
use crate::generated_cards::{
    DRAGON_MINION_TYPE, MINION_TYPES, required_cast_region,
};
use crate::grid::{GRID_H, GRID_W, Loc, Region, TerrainMasks, adjacent_area, bit, nearby_mask, sq_of};
use crate::state::{GameState, PlayerId, Unit};
use smallvec::SmallVec;


pub(crate) const REGIONS: [Region; 4] = [
    Region::Surface,
    Region::Underground,
    Region::Underwater,
    Region::Void,
];

pub(crate) fn effect_locations(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    terrain: &TerrainMasks,
) -> [u32; 4] {
    let restrictions = summon_permissions(state, player, card, terrain);
    REGIONS.map(|region| {
        let footprint = crate::ecs::geometry::Footprint::for_entry(card);
        // A body that covers its area safely may be anchored on a void square.
        let safely = region == Region::Surface
            && matches!(footprint, Some(crate::ecs::geometry::Footprint::OuterRing | crate::ecs::geometry::Footprint::EveryLocation));
        let allowed = (terrain.locations(region) | if safely { terrain.void } else { 0 })
            & restrictions[region as usize]
            & !crate::catalog::artifacts_avatars::artifact_summon_bans(state, Some(player), card, region);
        if footprint.is_none() {
            return allowed;
        }
        crate::ecs::geometry::squares(allowed)
            .filter(|&sq| crate::ecs::geometry::can_summon_at(state, card, Loc { sq, region }))
            .fold(0, |mask, sq| mask | bit(sq))
    })
}

fn summon_permissions(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    terrain: &TerrainMasks,
) -> [u32; 4] {
    let def = card.def();
    let available = !summon_entry_bans(def, terrain);
    if matches!(card.summon_modifier(), Some(crate::generated_rule_permissions::SummonModifier::UndergroundAmbush { .. })) {
        [0, available, 0, 0]
    } else if matches!(card.tether(),Some(crate::generated_rule_permissions::Tether::FollowAvatar {summon_here:true,..})) {
        at_avatar(state, player, [available; 4])
    } else {
        [available; 4]
    }
}

pub(crate) fn summon_allowed(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    dest: Loc,
    terrain: &TerrainMasks,
) -> bool {
    summon_permissions(state, player, card, terrain)[dest.region as usize] & bit(dest.sq) != 0
        && crate::ecs::geometry::can_summon_at(state, card, dest)
}

fn at_avatar(state: &GameState, player: PlayerId, areas: [u32; 4]) -> [u32; 4] {
    let mut result = [0; 4];
    if let Some(avatar) = state.avatar_of(player) {
        for at in crate::ecs::geometry::locations(state, avatar) {
            result[at.region as usize] |= areas[at.region as usize] & bit(at.sq);
        }
    }
    result
}

pub(crate) fn all_minions_burrow(state: &GameState) -> bool {
    state.sites.iter().flatten().any(|site| {
        matches!(site.card.digging_grant(), Some(DiggingGrant::AllMinions {earth})
            if !site.is_rubble && !state.site_is_silenced(site.sq) && !state.acid_rain_at(site.sq)
                && state.thresholds_of(site.controller).earth >= earth)
    })
}

pub(crate) fn digging_area(state: &GameState, source: &crate::state::Unit) -> u32 {
    let Some(DiggingGrant::AlliedOnSites { diagonal }) = source.card.digging_grant() else {return 0};
    if source.is_avatar || source.silenced || source.is_disabled() {return 0;}
    if diagonal { nearby_mask(source.sq,state.edges_connected()) }
    else { adjacent_area(source.sq,state.edges_connected()) }
}

pub(crate) fn granted_burrowing(
    state: &GameState,
    unit: &crate::state::Unit,
    grants: Option<(bool, [u32; 2])>,
) -> bool {
    if unit.is_avatar { return false; }
    if grants.map_or_else(|| all_minions_burrow(state), |(global, _)| global)
        && !state.unit_ignores_site_abilities(unit)
    {
        return true;
    }
    state.sites[unit.sq as usize].is_some() && match grants {
        Some((_, areas)) => areas[usize::from(unit.before_conditional_control())] & bit(unit.sq) != 0,
        None => state.units.iter().any(|source| source.before_conditional_control() == unit.before_conditional_control()
            && digging_area(state, source) & bit(unit.sq) != 0),
    }
}

pub(crate) fn locations(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    own_sites: u32,
    terrain: &TerrainMasks,
) -> [u32; 4] {
    if card.def().is_token {
        return [0; 4];
    }
    let required = required_cast_region(card);
    let mut legal = effect_locations(state, player, card, terrain);
    let def = card.def();
    if !def.keywords.has(Keywords::BURROWING) && !terrain.all_minions_burrow && !matches!(card.summon_modifier(), Some(crate::generated_rule_permissions::SummonModifier::UndergroundAmbush { .. })) {
        let grants = if state.evil_in_hand(player, card)
            && !crate::catalog::permanent_actions::card_ignores_sites(card)
        {
            state.sites.iter().flatten().fold(0, |area, site| {
                area | crate::catalog::site_modifiers::hellmouth_area(state, site)
            })
        } else {
            0
        };
        legal[Region::Underground as usize] &= grants;
    }
    if !def.keywords.has(Keywords::SUBMERGE) {
        legal[Region::Underwater as usize] = 0;
    }
    if !def.keywords.has(Keywords::VOIDWALK) {
        legal[Region::Void as usize] &= crate::catalog::special_actions::dreamer_voids(state, player);
    }
    if let Some(override_sites) = crate::catalog::minion_modifiers::cast_site_override(state, player, card, own_sites)
        .or_else(|| crate::catalog::minion_restrictions::cast_site_override(state, player, card, own_sites, terrain))
        .or_else(|| crate::catalog::minion_genesis::cast_site_override(card, terrain))
    {
        return [legal[Region::Surface as usize] & override_sites, 0, 0, 0];
    }
    let edge_row = |y| bit(sq_of(0, y)) | bit(sq_of(GRID_W - 1, y));
    let mut squares = u32::MAX;
    if card.cast_to_outer_columns() {
        squares &= (0..GRID_H).fold(0, |mask, y| mask | edge_row(y));
    }
    if card.cast_to_corners() {
        squares &= edge_row(0) | edge_row(GRID_H - 1);
    }
    if card.cast_in_void() {
        return [0, 0, 0, legal[Region::Void as usize] & squares];
    }
    let water = card.cast_to_water_only();
    let isolated = card.cast_without_nearby_allies();
    if water || isolated {
        squares &= if water { terrain.water } else { terrain.land | terrain.water };
        if isolated {
            squares &= crate::catalog::minion_combat::squares_without_nearby_allies(state, player, terrain.wrap);
        }
        return [legal[Region::Surface as usize] & squares, 0, 0, 0];
    }
    let extra_sites = crate::catalog::sites_auras::aura_summon_sites(state, player, card)
        | crate::catalog::sites_auras::site_cast_locations(state, card)
        | crate::catalog::site_modifiers::site_cast_locations(state, player, card)
        | crate::catalog::minion_restrictions::extra_cast_sites(state, player)
        | crate::catalog::minion_modifiers::enemy_free_cast_sites(state, player, card)
        | crate::catalog::minion_conditions::elite_or_unique_cast_sites(state, card);
    let blocked_sites = crate::catalog::minion_restrictions::blocked_cast_sites(state, player);
    let areas = REGIONS.map(|region| {
        if let Some(anchors) = crate::ecs::geometry::summon_anchors(state, card, player, region) {
            return anchors & legal[region as usize] & squares;
        }
        let permitted = if required.is_some_and(|required| required != region) {
            0
        } else if region == Region::Void || (card.cast_under_any_site() && region != Region::Surface) {
            u32::MAX
        } else {
            own_sites
                | extra_sites
                | if region == Region::Surface && card.def().keywords.has(Keywords::VOIDWALK) {
                    terrain.void_overlap
                } else { 0 }
        };
        legal[region as usize] & permitted & squares & if region == Region::Void { u32::MAX } else { !blocked_sites }
    });
    if card.replaces_avatar_on_cast() {
        at_avatar(state, player, areas)
    } else {
        areas
    }
}

use crate::generated_rule_permissions::{DestinationPrice, DiggingGrant, PriceRarity};
impl PriceRarity {
    pub(crate) fn matches(self, rarity:Rarity)->bool {
        matches!((self,rarity),(Self::Ordinary,Rarity::Ordinary)|(Self::Exceptional,Rarity::Exceptional)
            |(Self::Elite,Rarity::Elite)|(Self::Unique,Rarity::Unique))
    }
}

impl DestinationPrice {
    fn quote(self, card:CardId, here:bool) -> Option<(u16,bool)> {
        match self {
            Self::Rarity {target, nearby, less} if (here || nearby) && target.matches(card.def().rarity) => Some((less.into(),false)),
            Self::Dragon {less,waive_threshold} if here && is_dragon(card) => Some((less.into(),waive_threshold)),
            _ => None,
        }
    }
}

pub(crate) fn is_dragon(card: CardId) -> bool {
    card.def().cast_type() == CardType::Minion
        && MINION_TYPES[usize::from(card.0)] & DRAGON_MINION_TYPE != 0
}

pub(crate) fn location_discount(
    state: &GameState,
    card: CardId,
    at: Loc,
    wrap: bool,
    threshold_met: bool,
) -> Option<u16> {
    let Some(destination) = state.sites[usize::from(at.sq)] else {
        return threshold_met.then_some(0);
    };
    let (mut discount, mut waive) =
        crate::catalog::sites_auras::site_cast_discount_and_no_threshold(state, card, at.sq);
    for sq in crate::ecs::geometry::squares(nearby_mask(at.sq,wrap)) {
        let Some(site)=state.sites[usize::from(sq)] else { continue };
        let Some((amount,free))=site.card.destination_price().and_then(|rule| rule.quote(card,site.sq==destination.sq)) else {continue};
        if !site.is_rubble && !state.site_is_silenced(sq) && !state.acid_rain_at(sq) {
            discount+=amount;
            waive|=free;
        }
    }
    (threshold_met || waive).then_some(discount)
}

pub(crate) fn can_waive_threshold(state: &GameState, player: PlayerId, card: CardId) -> bool {
    is_dragon(card)
        || (crate::courts::allows_knight_cast_without_threshold(state)
            && card.is_knight_sir_or_dame())
        || state.destination_cast_grants.iter().any(|grant| grant.could_waive_threshold(state, player, card))
}

pub(crate) struct LocationQuote {
    pub(crate) cost: u16,
    grants: SmallVec<[u32; 2]>,
}

impl LocationQuote {
    pub(crate) fn plain(cost: u16) -> Self {
        Self { cost, grants: SmallVec::new() }
    }

    pub(crate) fn pay(self, state: &mut GameState, player: PlayerId) {
        state.record_mana_spent(player, self.cost);
        crate::casting::destination_grant::consume(state, &self.grants);
    }

    /// Pay for a cast of `card` that may cost life, and pay its declared extra costs.
    pub(crate) fn pay_cast(self, state: &mut GameState, player: PlayerId, card: CardId) {
        crate::casting::costs::spend(state, player, self.cost);
        crate::casting::destination_grant::consume(state, &self.grants);
        crate::casting::costs::commit(state, player, card);
    }
}

pub(crate) fn quote_location(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    at: Loc,
    terrain: &TerrainMasks,
    cost: u16,
    mut threshold_met: bool,
) -> Option<LocationQuote> {
    let mut quote = LocationQuote::plain(cost);
    let mut reduction: u16 = 0;
    let mut free = false;
    for (id, effect) in state.destination_cast_grants.iter().filter_map(|grant| {
        grant.price_effect(state, player, card, at)
    }) {
        quote.grants.push(id);
        match effect {
            PriceEffect::DiscountAndWaiveThreshold => {
                reduction = reduction.saturating_add(1);
                threshold_met = true;
            }
            PriceEffect::Free => free = true,
        }
    }
    let discount = location_discount(state, card, at, terrain.wrap, threshold_met)?;
    quote.cost = if free {
        0
    } else {
        intrinsic_location_cost(state, player, card, at, terrain,
            cost.saturating_sub(discount).saturating_sub(reduction))
    };
    Some(quote)
}

pub(crate) fn location_cost(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    at: Loc,
    terrain: &TerrainMasks,
    cost: u16,
    threshold_met: bool,
) -> Option<u16> {
    quote_location(state, player, card, at, terrain, cost, threshold_met).map(|quote| quote.cost)
}

pub(crate) enum Population {
    HereOrAdjacent,
    EnemiesInWaterBody,
}

fn intrinsic_location_cost(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    at: Loc,
    terrain: &TerrainMasks,
    cost: u16,
) -> u16 {
    // All cast origins reach this quote. Apply intrinsic discounts exactly once.
    let cost = cost.saturating_sub(crate::catalog::minion_modifiers::cost_reduction(state, player, card));
    if let Some(discounted) = crate::catalog::minion_conditions::cast_cost_override(state, player, card, cost) {
        return discounted;
    }
    let Some((population, amount)) = card.location_reduction() else { return cost };
    let count = match population {
        Population::HereOrAdjacent => {
            let area = adjacent_area(at.sq, terrain.wrap);
            state.units.iter().filter(|unit| area & bit(unit.sq) != 0).count()
        }
        Population::EnemiesInWaterBody => {
            let body = crate::catalog::minion_combat::water_body_mask(at.sq, *terrain);
            state.units.iter().filter(|u| u.controller != player && body & bit(u.sq) != 0).count()
        }
    };
    cost.saturating_sub(amount.saturating_mul(count as u16))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MarkedCastPolicy {
    pub setup_squares: u8,
    pub discount: u8,
}

pub(crate) fn marked_cast_policy(state: &GameState, player: PlayerId) -> Option<MarkedCastPolicy> {
    let avatar = state.avatar_of(player)?;
    if avatar.is_disabled() || avatar.silenced {
        return None;
    }
    avatar.card.marked_cast_policy()
}

pub(crate) fn marked_cast_discount(state: &GameState, player: PlayerId) -> u16 {
    u16::from(marked_cast_policy(state, player).map_or(0, |p| p.discount))
}

pub(crate) fn mark_available(state: &GameState, player: PlayerId, sq: u8) -> bool {
    state.active_player == player
        && state.harbinger_used_turn[player as usize] != Some(state.turn)
        && state.harbinger_squares[player as usize] & bit(sq) != 0
        && marked_cast_policy(state, player).is_some()
}

pub(crate) fn marked_locations(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    own_sites: u32,
    terrain: &TerrainMasks,
) -> [u32; 4] {
    let marked = state.harbinger_squares[player as usize];
    if marked == 0 || !mark_available(state, player, marked.trailing_zeros() as u8) {
        return [0; 4];
    }
    locations(state, player, card, own_sites | marked, terrain).map(|area| area & marked)
}

pub(crate) fn cast_cost_at(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster: &Unit,
    origin: Option<Loc>,
    source: Option<CastSource>,
) -> Option<u16> {
    cast_cost_with_base(state, player, card, caster, origin, card.def().cost.unwrap_or(0), source)
}

pub(crate) fn cast_cost_with_base(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster: &Unit,
    origin: Option<Loc>,
    base: u8,
    source: Option<CastSource>,
) -> Option<u16> {
    if !can_cast_from_hand(state, player, caster) {
        return None;
    }
    quote_cast(state, player, card, caster, origin, base, source)
}

pub(crate) fn hand_casters(state: &GameState, player: PlayerId) -> SmallVec<[&Unit; 4]> {
    state
        .units
        .iter()
        .filter(|unit| can_cast_from_hand(state, player, unit))
        .collect()
}

fn can_cast_from_hand(state: &GameState, player: PlayerId, caster: &Unit) -> bool {
    !caster.marked_for_death && state.can_cast_spells(player, caster)
}

fn quote_cast(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster: &Unit,
    origin: Option<Loc>,
    base: u8,
    source: Option<CastSource>,
) -> Option<u16> {
    let origin = crate::casting::permanent::cast_location(state, caster, origin)?;
    state.permits_cast(caster, card).then(|| {
        let price = |base| {
            crate::courts::cast_price_with_base(state, player, card.def(), origin, Some(caster), base)
                .fixed()
        };
        let normal = price(u16::from(base));
        crate::casting::costs::alternative_price(state, player, card, source, normal, || price(0))
    })
}

/// Reuse the casting options for all minions offered from one hand.
pub(crate) struct HandCasts<'a> {
    state: &'a GameState,
    player: PlayerId,
    terrain: &'a TerrainMasks,
    own_sites: u32,
    mana: u16,
    casters: SmallVec<[&'a Unit; 4]>,
}

impl<'a> HandCasts<'a> {
    pub(crate) fn new(
        state: &'a GameState,
        player: PlayerId,
        terrain: &'a TerrainMasks,
        mana: u16,
    ) -> Self {
        Self {
            state,
            player,
            terrain,
            mana,
            own_sites: state.site_owner_mask(player),
            casters: hand_casters(state, player),
        }
    }

    pub(crate) fn offer(&self, idx: usize, card: CardId, out: &mut Vec<Action>) {
        let Self {
            state,
            player,
            terrain,
            own_sites,
            mana,
            ..
        } = *self;
        if state.next_id == 0 {
            return;
        }
        let areas = locations(state, player, card, own_sites, terrain);
        let marked = marked_locations(state, player, card, own_sites, terrain);
        let discount = marked_cast_discount(state, player);
        let base_threshold_met = state.thresholds_of(player).meets(card.def().thresholds);
        for caster in &self.casters {
            let threshold_met = base_threshold_met
                || crate::catalog::artifacts_avatars::mix_ignores_threshold(
                    state,
                    caster.id,
                    card.def(),
                );
            for origin in crate::casting::permanent::cast_origins(state, caster, card) {
                let source = CastSource::Hand(idx);
                let Some(cost) = quote_cast(state, player, card, caster, origin, card.def().cost.unwrap_or(0), Some(source)) else { continue };
                let mut offer = |areas, choice: MinionCost| {
                    for_each_location(areas, |dest| {
                        let Some(price) = location_cost(state, player, card, dest, terrain, cost, threshold_met) else { return };
                        let price = if choice.use_mark { price.saturating_sub(discount) } else { price };
                        if mana < price.saturating_sub(crate::casting::costs::max_reduction(state, player, card, caster.id, source, Some(dest))) {
                            return;
                        }
                        let Loc { sq, region } = dest;
                        let action = if choice == MinionCost::NORMAL && origin.is_none() {
                            match u8::try_from(idx) {
                                Ok(hand_idx) if caster.is_avatar => Action::CastMinion {
                                    hand_idx,
                                    sq,
                                    region,
                                },
                                _ => Action::CastMinionWithCaster {
                                    hand_idx: idx,
                                    caster_id: caster.id,
                                    sq,
                                    region,
                                },
                            }
                        } else {
                            Action::cast(
                                CastSource::Hand(idx),
                                caster.id,
                                origin,
                                CastTarget::Minion { dest, cost: choice },
                            )
                        };
                        out.push(action);
                    });
                };
                offer(areas, MinionCost::NORMAL);
                offer(marked, MinionCost::MARKED);
            }
        }
    }
}

pub(super) fn for_each_location(areas: [u32; 4], mut push: impl FnMut(Loc)) {
    for (region, mut squares) in REGIONS.into_iter().zip(areas) {
        while squares != 0 {
            let sq = squares.trailing_zeros() as u8;
            squares &= squares - 1;
            push(Loc { sq, region });
        }
    }
}
