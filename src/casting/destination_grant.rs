//! Effects that modify the next matching cast at a site or location.

use crate::cards::{CardId, CardType};
use crate::ecs::{geometry, site_genesis::Occurrence};
use crate::grid::Loc;
use crate::state::{GameState, PlayerId, Unit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum SiteFilter {
    Beast,
    Evil,
}

impl SiteFilter {
    fn matches(self, state: &GameState, player: PlayerId, card: CardId) -> bool {
        card.def().cast_type() == CardType::Minion
            && match self {
                Self::Beast => {
                    use crate::generated_cards::{BEAST_MINION_TYPE, MINION_TYPES};
                    MINION_TYPES[usize::from(card.0)] & BEAST_MINION_TYPE != 0
                }
                Self::Evil => state.evil_in_hand(player, card),
            }
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum Rule {
    DiscountAtSite {
        site: Occurrence,
        filter: SiteFilter,
    },
    FreeDragonAtLocation {
        dragon_only:bool,
        at: Loc,
        player: PlayerId,
    },
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Grant {
    id: u32,
    turn: u16,
    rule: Rule,
}

pub(crate) enum PriceEffect {
    DiscountAndWaiveThreshold,
    Free,
}

impl Grant {
    fn add(state: &mut GameState, rule: Rule) {
        let id = state.effect_timestamp();
        state.destination_cast_grants.push(Self {
            id,
            turn: state.turn,
            rule,
        });
    }

    pub(crate) fn site(state: &mut GameState, site: Occurrence, filter: SiteFilter) {
        Self::add(state, Rule::DiscountAtSite { site, filter });
    }

    pub(crate) fn could_waive_threshold(
        self,
        state: &GameState,
        player: PlayerId,
        card: CardId,
    ) -> bool {
        self.turn == state.turn
            && matches!(self.rule, Rule::DiscountAtSite { filter, .. } if filter.matches(state, player, card))
    }

    pub(crate) fn price_effect(
        self,
        state: &GameState,
        player: PlayerId,
        card: CardId,
        dest: Loc,
    ) -> Option<(u32, PriceEffect)> {
        if self.turn != state.turn {
            return None;
        }
        let effect = match self.rule {
            Rule::DiscountAtSite { site, filter }
                if filter.matches(state, player, card)
                    && site
                        .find(state)
                        .is_some_and(|site| !site.is_rubble && site.sq == dest.sq) =>
            {
                PriceEffect::DiscountAndWaiveThreshold
            }
            Rule::FreeDragonAtLocation { at, player: caster,dragon_only }
                if at == dest && player == caster && (!dragon_only || crate::casting::minion::is_dragon(card)) =>
            {
                PriceEffect::Free
            }
            _ => return None,
        };
        Some((self.id, effect))
    }
}

pub(crate) fn consume(state: &mut GameState, grants: &[u32]) {
    if !grants.is_empty() {
        state
            .destination_cast_grants
            .retain(|grant| !grants.contains(&grant.id));
    }
}

pub(crate) fn caelestis_locations(
    state: &GameState,
    unit: &Unit,
    mut offer: impl FnMut(Option<u8>, Loc),
) {
    if !matches!(unit.card.interaction(),Some(crate::generated_rule_permissions::Interaction::TapNextFreeCastHere{..}))
        || unit.silenced
        || unit.marked_for_death
        || !crate::combat::can_move_or_attack(state, state.active_player, unit)
    {
        return;
    }

    for at in geometry::locations(state, unit) {
        offer(unit.footprint.is_some().then_some(at.sq), at);
    }
}

pub(crate) fn activate_caelestis(
    state: &mut GameState,
    index: usize,
    ability_idx: u8,
    target_sq: Option<u8>,
    target_unit: Option<u16>,
) -> Result<(), &'static str> {
    if ability_idx != 0 || target_unit.is_some() {
        return Err("illegal Caelestis ability");
    }
    let unit = state.units[index];
    let mut chosen = None;
    caelestis_locations(state, &unit, |choice, at| {
        if choice == target_sq {
            chosen = Some(at);
        }
    });
    let at = chosen.ok_or("Caelestis must be able to tap at the chosen location")?;
    let Some(crate::generated_rule_permissions::Interaction::TapNextFreeCastHere{dragon_only})=unit.card.interaction() else{return Err("missing price grant")};
    state.units[index].tapped = true;
    state.units[index].interact();
    Grant::add(
        state,
        Rule::FreeDragonAtLocation {
            dragon_only,
            at,
            player: unit.controller,
        },
    );
    Ok(())
}
