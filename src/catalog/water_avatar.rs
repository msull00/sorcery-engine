use std::num::NonZeroU32;

use crate::cards::Keywords;
use crate::effects::{HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, check_state_based_with, Activation};
use crate::grid::{Loc, Region, adjacent_mask, bit, nearby_mask};
use crate::sites::rules::{resolve_vindictive, vindictive_reactions};
use crate::state::{GameState, Phase, Unit};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct WaterFloodRule {
    pub(crate) diagonal_reach: bool,
    pub(crate) teleport: bool,
    pub(crate) tap_non_submerged: bool,
}

fn flood_rule(unit: &Unit) -> Option<WaterFloodRule> {
    unit.is_avatar.then(|| unit.card.water_flood_rule()).flatten()
}

pub(crate) fn is_water_avatar(unit: &Unit) -> bool {
    flood_rule(unit).is_some()
}

fn target_sites(state: &GameState, avatar: &Unit) -> u32 {
    let Some(rule) = flood_rule(avatar) else {
        return 0;
    };
    if avatar.tapped
        || avatar.silenced
        || avatar.is_disabled()
        || avatar.region != Region::Surface
    {
        return 0;
    }
    let terrain = state.terrain_masks();
    let mut body = bit(avatar.sq) & terrain.water;
    let mut frontier = body;
    let mut targets = 0;
    while frontier != 0 {
        let sq = frontier.trailing_zeros() as u8;
        frontier &= frontier - 1;
        let adjacent = adjacent_mask(sq, terrain.wrap);
        targets |= if rule.diagonal_reach {
            nearby_mask(sq, terrain.wrap)
        } else {
            adjacent | bit(sq)
        };
        let newly_connected = adjacent & terrain.water & !body;
        body |= newly_connected;
        frontier |= newly_connected;
    }
    targets & (terrain.land | terrain.water)
}

pub(crate) fn offer(state: &GameState, avatar: &Unit, out: &mut Vec<Action>) {
    let Some(rule) = flood_rule(avatar) else {
        return;
    };
    let mut squares = target_sites(state, avatar);
    while squares != 0 {
        let sq = squares.trailing_zeros() as u8;
        squares &= squares - 1;
        out.push(Action::ActivateAbility {
            source_id: avatar.id,
            ability: Activation::Printed { slot: 0, target_sq: Some(sq), target_unit: None },
        });
        if rule.teleport {
            out.push(Action::FloodAndTeleport { sq });
        }
    }
}

pub(crate) fn activate<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    avatar: Unit,
    sq: u8,
    teleport: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let Some(rule) = flood_rule(&avatar) else {
        return Err("illegal flood ability");
    };
    if (teleport && !rule.teleport)
        || sq as usize >= state.sites.len()
        || target_sites(state, &avatar) & bit(sq) == 0
    {
        return Err("illegal flood ability");
    }

    let player = avatar.controller;
    let source = state.avatar_of_mut(player).expect("validated avatar");
    source.tapped = true;
    source.interact();
    if TRACE {
        trace.push(TraceHit {
            card: avatar.card,
            controller: player,
            hook_kind: HookKind::Activate,
        });
    }

    let affects_site =
        state.sites[sq as usize].is_some_and(|site| !site.card.immutable_site());
    let reactions = vindictive_reactions(state, player, if affects_site { bit(sq) } else { 0 });
    // The old and new flooding change together. Other sources stay in place.
    for site in state.sites.iter_mut().flatten() {
        site.standing_wave_at[player as usize] = None;
    }
    if affects_site {
        let stamp = NonZeroU32::new(state.effect_timestamp());
        state.sites[sq as usize].as_mut().unwrap().standing_wave_at[player as usize] = stamp;
    }
    resolve_vindictive::<TRACE>(state, player, &reactions, 1, HookKind::SiteModified, trace);

    if rule.tap_non_submerged {
        for index in 0..state.units.len() {
            let unit = state.units[index];
            if !unit.is_avatar
                && crate::ecs::geometry::occupies(state, &unit, crate::grid::Loc { sq, region: Region::Surface })
                && (unit.is_disabled() || !state.unit_keywords(&unit).has(Keywords::SUBMERGE))
            {
                state.units[index].tapped = true;
                state.units[index].skip_untap = true;
            }
        }
    }
    check_state_based_with::<TRACE, R>(state, registry, trace);

    if teleport && state.phase != Phase::Over && avatar.sq != sq {
        let teleport = Teleport { avatar_id: avatar.id, square: sq };
        if state.death_flow.is_some() {
            crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::WaterTeleport(teleport));
        } else {
            teleport.resume::<TRACE, R>(state, registry, trace);
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Teleport {
    avatar_id: u16,
    square: u8,
}

impl Teleport {
    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let Some(slot) = state.unit_index(self.avatar_id) else { return };
        let avatar = state.units[slot];
        let to = Loc { sq: self.square, region: Region::Surface };
        if state.phase == Phase::Over
            || state.sites[usize::from(self.square)].is_none()
            || (state.terrain_masks().three_power_entry_bans & bit(self.square) != 0
                && state.meets_entry_limit(&avatar))
        {
            return;
        }
        let moves = crate::catalog::cage::teleport_unit_with_moves(state, slot, to);
        crate::catalog::cage::Arrivals::new(moves)
            .resume::<TRACE, R>(state, registry, trace);
    }
}
