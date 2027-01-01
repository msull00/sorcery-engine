use crate::cards::{CardId, CardType};
use crate::courts::CastPrice;
use crate::engine::{Action, CastSource, CastTarget};
use crate::grid::{Loc, NUM_SQUARES, Region, TerrainMasks, bit};
use crate::state::{GameState, PlayerId};
use crate::summon::MinionEntry;

/// Animist's permission belongs to the player, even when Vivien supplies it.
fn power_per_cost(state: &GameState, player: PlayerId) -> Option<i16> {
    use crate::generated_rule_permissions::AvatarCastMode::HandMagicAsSpirit;
    use crate::generated_rule_permissions::borrowing::Borrow::PrintedInRealm;

    let borrowers = state.units.iter().filter(|unit| {
        unit.controller == player
            && matches!(
                unit.card.borrowing(),
                Some(PrintedInRealm { avatars: true, .. })
            )
    });
    state
        .avatar_of(player)
        .into_iter()
        .chain(borrowers)
        .find_map(|unit| {
            if unit.silenced || unit.is_disabled() {
                return None;
            }
            crate::abilities_layer::rule(state, unit, |card| match card.avatar_cast_mode() {
                Some(HandMagicAsSpirit { power_per_cost }) => Some(power_per_cost),
                _ => None,
            })
        })
}

fn is_spirit_spell(state: &GameState, player: PlayerId, card: CardId) -> bool {
    card.def().card_type == CardType::Magic
        && state.thresholds_of(player).meets(card.def().thresholds)
}

pub(crate) fn entry_allowed(state: &GameState, player: PlayerId, terrain: &TerrainMasks, dest: Loc, power: i16) -> bool {
    if usize::from(dest.sq) >= NUM_SQUARES {
        return false;
    }
    let square = bit(dest.sq);
    terrain.locations(dest.region) & square != 0
        && terrain.summon_bans & square == 0
        && crate::catalog::minion_restrictions::blocked_entry_sites(state, player, None) & square == 0
        && (power < crate::generated_rule_permissions::ENTRY_POWER || terrain.three_power_entry_bans & square == 0)
}

/// The player's own sites, and those another card opens to a minion with this power.
fn cast_sites(state: &GameState, player: PlayerId, card: CardId, power: i16) -> u32 {
    use crate::catalog::site_modifiers::{casts_to_any_site, grants_stealthed_cast, spirit_cast_sites};
    let any = casts_to_any_site(state, player, power);
    let open = state.sites.iter().flatten()
        .filter(|site| !site.is_rubble && (any || grants_stealthed_cast(state, site, player)))
        .fold(0, |mask, site| mask | bit(site.sq));
    state.site_owner_mask(player)
        | open
        | spirit_cast_sites(state, player)
        | crate::catalog::sites_auras::summon_sites(state, player, card)
        | crate::catalog::sites_auras::open_cast_sites(state)
        | crate::catalog::minion_restrictions::extra_cast_sites(state, player)
}

struct Caster {
    fixed_dest: Option<Loc>,
    price: CastPrice,
}

impl Caster {
    fn find(
        state: &GameState,
        player: PlayerId,
        card: CardId,
        id: u16,
        origin: Option<Loc>,
    ) -> Option<Self> {
        if let Some(slot) = state.unit_index(id) {
            let unit = &state.units[slot];
            if unit.marked_for_death
                || !state.can_cast_spells(player, unit)
                || !state.permits_cast(unit, card)
                || (unit.footprint.is_some() && origin.is_none())
            {
                return None;
            }
            let at = crate::casting::permanent::cast_location(state, unit, origin)?;
            return Some(Self {
                fixed_dest: None,
                price: crate::courts::cast_price(state, player, card.def(), at, Some(unit)),
            });
        }
        let artifact = crate::casting::permanent::artifact_caster(state, player, id, card)?;
        let at = Loc {
            sq: artifact.sq,
            region: artifact.region,
        };
        if origin.is_some_and(|origin| origin != at) {
            return None;
        }
        Some(Self {
            fixed_dest: Some(at),
            price: crate::courts::cast_price(state, player, card.def(), at, None),
        })
    }

    fn quote(
        &self,
        state: &GameState,
        player: PlayerId,
        card: CardId,
        terrain: &TerrainMasks,
        dest: Loc,
        x: Option<u16>,
    ) -> Option<(i16, u16)> {
        let (power, cost) = match (card.def().cost, x) {
            (Some(printed), None) => (i16::from(printed), self.price.fixed()),
            (None, Some(x)) => (i16::try_from(x).ok()?, self.price.with_variable(x)?),
            _ => return None,
        };
        let power = power.checked_mul(power_per_cost(state, player)?)?;
        if !entry_allowed(state, player, terrain, dest, power)
            || !self.permits_destination(cast_sites(state, player, card, power), terrain, dest)
        {
            return None;
        }
        let cost = crate::casting::minion::location_cost(state, player, card, dest, terrain, cost, true)?;
        (cost <= state.available_mana(player)).then_some((power, cost))
    }

    fn permits_destination(&self, sites: u32, terrain: &TerrainMasks, dest: Loc) -> bool {
        self.fixed_dest.is_none_or(|at| at == dest)
            && sites & bit(dest.sq) != 0
            && (dest.region == Region::Surface
                || (dest.region == Region::Underground && terrain.all_minions_burrow))
    }

    fn offer(
        &self,
        state: &GameState,
        player: PlayerId,
        card: CardId,
        mut emit: impl FnMut(Loc, Option<u16>),
    ) {
        let terrain = state.terrain_masks();
        let mana = state.available_mana(player);
        let mut offer_at = |dest| {
            if card.def().cost.is_some() {
                if self
                    .quote(state, player, card, &terrain, dest, None)
                    .is_some()
                {
                    emit(dest, None);
                }
            } else if let Some(discount) = crate::casting::minion::location_discount(state, card, dest, terrain.wrap, true)
                && let Some(maximum_x) = self.price.max_variable(mana.saturating_add(discount))
            {
                for x in (0..=maximum_x.min(i16::MAX as u16)).map(Some) {
                    if self.quote(state, player, card, &terrain, dest, x).is_some() {
                        emit(dest, x);
                    }
                }
            }
        };
        if let Some(at) = self.fixed_dest {
            offer_at(at);
            return;
        }
        for region in [Region::Surface, Region::Underground] {
            if region == Region::Underground && !terrain.all_minions_burrow {
                continue;
            }
            // The quote for each square checks the power as well.
            for sq in crate::ecs::geometry::squares(cast_sites(state, player, card, 0) & terrain.locations(region)) {
                offer_at(Loc { sq, region });
            }
        }
    }
}

pub(crate) fn quote(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster_id: u16,
    origin: Option<Loc>,
    dest: Loc,
    x: Option<u16>,
) -> Result<(MinionEntry, u16), &'static str> {
    if power_per_cost(state, player).is_none() || !is_spirit_spell(state, player, card) {
        return Err("Animist cannot cast this card as a Spirit");
    }
    let caster =
        Caster::find(state, player, card, caster_id, origin).ok_or("illegal Spirit caster")?;
    let (power, cost) = caster
        .quote(state, player, card, &state.terrain_masks(), dest, x)
        .ok_or("invalid Spirit casting choices")?;
    let entry = MinionEntry::prepare_spirit(state, card, player, player, dest, power)
        .map_err(|_| "cannot prepare Spirit entry")?;
    Ok((entry, cost))
}

pub(crate) fn offer_hand(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    if power_per_cost(state, player).is_none() || state.remaining_unit_slots() == 0 {
        return;
    }
    let hand = &state.players[usize::from(player)].hand;
    let casters = crate::casting::minion::hand_casters(state, player);
    for (index, &card) in hand.iter().enumerate() {
        if !is_spirit_spell(state, player, card) || hand[..index].contains(&card) {
            continue;
        }
        let source = CastSource::Hand(index);
        let mut offer = |caster_id, origin| {
            let Some(caster) = Caster::find(state, player, card, caster_id, origin) else {
                return;
            };
            caster.offer(state, player, card, |dest, x| {
                let target = CastTarget::Spirit { dest, x };
                out.push(if let Some(origin) = origin {
                    Action::CastSpellFrom {
                        source,
                        caster_id,
                        origin,
                        target,
                    }
                } else {
                    Action::CastSpell {
                        source,
                        caster_id,
                        target,
                    }
                });
            });
        };
        for unit in &casters {
            if unit.footprint.is_some() {
                for at in crate::ecs::geometry::locations(state, unit) {
                    offer(unit.id, Some(at));
                }
            } else {
                offer(unit.id, None);
            }
        }
        for artifact in &state.artifacts {
            offer(artifact.id, None);
        }
    }
}
