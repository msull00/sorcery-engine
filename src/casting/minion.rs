use crate::cards::{CardId, CardType, Keywords, Rarity};
use crate::casting::destination_grant::PriceEffect;
use crate::ecs::geometry;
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
    let allowed = summon_permissions(state, player, card, terrain);
    let shape = geometry::Footprint::for_entry(card);
    REGIONS.map(|region| {
        let mut available = terrain.locations(region) & allowed[region as usize];
        let Some(footprint) = shape else { return available };
        let mut anchors = available;
        if region == Region::Surface {
            let safe = matches!(footprint, geometry::Footprint::OuterRing | geometry::Footprint::EveryLocation);
            let voids = terrain.void & allowed[Region::Void as usize];
            if safe || card.def().keywords.has(Keywords::VOIDWALK) {
                available |= voids;
            }
            // A body that covers its area safely can have an anchor in the void.
            if safe { anchors |= voids; }
        }
        geometry::squares(anchors)
            .filter(|&sq| geometry::fits(sq, shape, terrain.wrap)
                && geometry::square_mask(shape, sq) & !available == 0)
            .fold(0, |mask, sq| mask | bit(sq))
    })
}

/// Restrict a direct summon to locations nearby any part of its source.
/// Both locations must share a region. The Void can belong to two.
pub(crate) fn nearby_effect_locations(
    state: &GameState, player: PlayerId, card: CardId, origins: impl IntoIterator<Item = Loc>,
) -> [u32; 4] {
    use crate::ecs::geometry::{locations_share_region, squares};

    let terrain = state.terrain_masks();
    let allowed = effect_locations(state, player, card, &terrain);
    let mut result = [0; 4];
    for origin in origins {
        let nearby = nearby_mask(origin.sq, terrain.wrap);
        for (region, mask) in REGIONS.into_iter().zip(allowed) {
            for sq in squares(mask & nearby) {
                if locations_share_region(state, origin, Loc { sq, region }) {
                    result[region as usize] |= bit(sq);
                }
            }
        }
    }
    result
}

fn summon_permissions(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    terrain: &TerrainMasks,
) -> [u32; 4] {
    // A summon enters every occupied site, whatever its source. Apply
    // unconditional entry bans before adding any special casting permission.
    let site_bans = if crate::catalog::permanent_actions::card_ignores_sites(card) {
        0
    } else {
        summon_entry_bans(card.def(), terrain)
    } | crate::catalog::minion_restrictions::blocked_entry_sites(state, player, None);
    let available = REGIONS.map(|region| {
        let blocked = if region == Region::Void { 0 } else { site_bans };
        !blocked & !crate::catalog::artifacts_avatars::artifact_summon_bans(state, player, card, region)
    });
    if matches!(card.summon_modifier(), Some(crate::generated_rule_permissions::SummonModifier::UndergroundAmbush { .. })) {
        [0, available[Region::Underground as usize], 0, 0]
    } else if matches!(card.tether(),Some(crate::generated_rule_permissions::Tether::FollowAvatar {summon_here:true,..})) {
        at_avatar(state, player, available)
    } else {
        available
    }
}

pub(crate) fn summon_allowed(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    dest: Loc,
    terrain: &TerrainMasks,
) -> bool {
    let legal = if geometry::Footprint::for_entry(card).is_some() {
        effect_locations(state, player, card, terrain)
    } else {
        summon_permissions(state, player, card, terrain)
    };
    legal[dest.region as usize] & bit(dest.sq) != 0
}

/// A card that says "summon here" specifies the destination. If its
/// footprint fits, the player may try. Entry then checks prohibitions and
/// mandatory costs, banishing a failed summon (Codex, Summon).
pub(crate) fn can_attempt_fixed_summon(state: &GameState, card: CardId, dest: Loc) -> bool {
    geometry::fits(dest.sq, geometry::Footprint::for_entry(card), state.edges_connected())
}

/// When a player chooses where to summon, offer legal locations only.
/// A direct summon does not require an owned site or casting keywords.
pub(crate) fn can_summon_at(state: &GameState, player: PlayerId, card: CardId, dest: Loc) -> bool {
    summon_allowed(state, player, card, dest, &state.terrain_masks())
}

/// Keep the legal anchors whose area contains at least one permitted square.
fn covering(card: CardId, anchors: u32, permitted: u32) -> u32 {
    let shape = geometry::Footprint::for_entry(card);
    if shape.is_none() { return anchors & permitted; }
    geometry::squares(anchors)
        .filter(|&sq| geometry::square_mask(shape, sq) & permitted != 0)
        .fold(0, |mask, sq| mask | bit(sq))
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
    let Some(DiggingGrant::AlliedOnSites { diagonal }) =
        crate::abilities_layer::active_rule(state, source, CardId::digging_grant)
    else { return 0 };
    // Nearby sites can be in a different region from the source.
    geometry::surrounding_squares(geometry::occupied_squares(source), state.edges_connected(), diagonal)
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
    let sites = geometry::occupied_sites(state, unit);
    let player = unit.before_conditional_control();
    match grants {
        Some((_, areas)) => areas[usize::from(player)] & sites != 0,
        None => state.units.iter().any(|source| source.before_conditional_control() == player
            && digging_area(state, source) & sites != 0),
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
    let any_site = crate::catalog::minion_genesis::cast_site_override(card, terrain);
    let required = required_cast_region(card);
    let mut legal = effect_locations(state, player, card, terrain);
    let def = card.def();
    if !def.keywords.has(Keywords::BURROWING) && !terrain.all_minions_burrow && !matches!(card.summon_modifier(), Some(crate::generated_rule_permissions::SummonModifier::UndergroundAmbush { .. })) {
        let grants = if state.evil_in_hand(player, card)
            && !crate::catalog::permanent_actions::card_ignores_sites(card)
        {
            // For the new any-site casts, Hellmouth must itself reach underground.
            state
                .sites
                .iter()
                .flatten()
                .filter(|site| any_site.is_none() || terrain.land & bit(site.sq) != 0)
                .fold(0, |area, site| {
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
    let at_sites = |surface, underground| {
        [
            legal[Region::Surface as usize] & surface,
            legal[Region::Underground as usize] & underground,
            0,
            0,
        ]
    };
    if let Some(sites) =
        crate::catalog::minion_modifiers::cast_site_override(state, player, card, own_sites)
    {
        // Harbinger adds marks to own_sites. Preserve existing surface offers,
        // but only controlled sites qualify for an allied underground cast.
        return at_sites(sites, sites & state.site_owner_mask(player));
    }
    if let Some(sites) = any_site {
        return at_sites(sites, sites);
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
    let areas = REGIONS.map(|region| {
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
        covering(card, legal[region as usize] & squares, permitted)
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
    // An oversized minion is cast to every site it will occupy.
    let body = geometry::square_mask(geometry::Footprint::for_entry(card), at.sq);
    if !geometry::squares(body).any(|sq| state.sites[usize::from(sq)].is_some()) {
        return threshold_met.then_some(0);
    }
    let (mut discount, mut waive, mut near) = (0, false, 0);
    for sq in geometry::squares(body) {
        let (amount, free) = crate::catalog::sites_auras::site_cast_discount_and_no_threshold(state, card, sq);
        discount += amount;
        waive |= free;
        near |= nearby_mask(sq, wrap);
    }
    for sq in geometry::squares(near) {
        let Some(site)=state.sites[usize::from(sq)] else { continue };
        let Some((amount,free))=site.card.destination_price().and_then(|rule| rule.quote(card, body & bit(sq) != 0)) else {continue};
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
            state.units.iter().filter(|unit| area & crate::ecs::geometry::occupied_squares(unit) != 0).count()
        }
        Population::EnemiesInWaterBody => {
            let body = crate::catalog::minion_combat::water_body_mask(at.sq, *terrain);
            state.units.iter().filter(|u| u.controller != player && body & crate::ecs::geometry::occupied_squares(u) != 0).count()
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
    locations(state, player, card, own_sites | marked, terrain)
        .map(|area| covering(card, area, marked))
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
    let private;
    let caster = if matches!(source, Some(CastSource::Private(_))) {
        private = caster.for_private_cast();
        &private
    } else {
        caster
    };
    if !ready_spellcaster(state, player, caster) {
        return None;
    }
    quote_cast(state, player, card, caster, origin, base, source)
}

pub(crate) fn hand_casters(state: &GameState, player: PlayerId) -> SmallVec<[&Unit; 4]> {
    state
        .units
        .iter()
        .filter(|unit| ready_spellcaster(state, player, unit))
        .collect()
}

fn ready_spellcaster(state: &GameState, player: PlayerId, caster: &Unit) -> bool {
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
    thresholds: crate::cards::Thresholds,
    casters: SmallVec<[&'a Unit; 4]>,
}

impl<'a> HandCasts<'a> {
    pub(crate) fn new(
        state: &'a GameState,
        player: PlayerId,
        terrain: &'a TerrainMasks,
        mana: u16,
        thresholds: crate::cards::Thresholds,
    ) -> Self {
        Self {
            state,
            player,
            terrain,
            mana,
            thresholds,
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
            thresholds,
            ..
        } = *self;
        if state.next_id == 0 {
            return;
        }
        let areas = locations(state, player, card, own_sites, terrain);
        let marked = marked_locations(state, player, card, own_sites, terrain);
        let discount = marked_cast_discount(state, player);
        let base_threshold_met = thresholds.meets(card.def().thresholds);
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

pub(crate) fn for_each_location(areas: [u32; 4], mut push: impl FnMut(Loc)) {
    for (region, mut squares) in REGIONS.into_iter().zip(areas) {
        while squares != 0 {
            let sq = squares.trailing_zeros() as u8;
            squares &= squares - 1;
            push(Loc { sq, region });
        }
    }
}
