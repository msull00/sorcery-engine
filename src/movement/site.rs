//! Moving sites and the occupants that travel with them.

use crate::effects::{HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, check_state_based_with, SiteTarget};
use crate::grid::{NUM_SQUARES, Region, TerrainMasks, adjacent_mask, bit, nearby_mask};
use crate::state::{GameState, PlayerId, Site};

pub(crate) fn site_can_move(state: &GameState, site: &Site) -> bool {
    !site.card.immutable_site()
        && !state.units.iter().any(|unit| {
            unit.sq == site.sq
                && unit.card.protects_own_site()
                && !unit.silenced
                && !unit.is_disabled()
        })
}

/// Test the final arrangement, including void locations carried by moving sites.
pub(crate) fn preserves_void(
    state: &GameState,
    terrain: TerrainMasks,
    vacancies: u32,
    destination: impl Fn(u8) -> u8,
) -> bool {
    let voids = crate::ecs::geometry::squares(terrain.void_overlap)
        .fold(vacancies, |mask, sq| mask | bit(destination(sq)));
    state.sites.iter().flatten().all(|site| {
        !crate::sites::play::requires_void(state, site)
            || adjacent_mask(destination(site.sq), terrain.wrap) & voids != 0
    })
}

pub(crate) fn swap_preserves_void(state: &GameState, first: u8, second: u8) -> bool {
    let terrain = state.terrain_masks();
    preserves_void(state, terrain, terrain.void, |sq| {
        if sq == first { second } else if sq == second { first } else { sq }
    })
}

fn flight_destinations(state: &GameState, player: PlayerId, site: &Site) -> u32 {
    let Some(crate::generated_rule_permissions::SiteFlight::ToVacancy {
        air, diagonal, once_per_turn,
    }) = site.card.site_flight() else { return 0 };
    if state.active_player != player
        || state.thresholds_of(player).air < air
        || site.controller != player
        || site.is_rubble
        || (once_per_turn && site.cloud_city_flew_turn == Some(state.turn))
        || state.site_is_silenced(site.sq)
        || state.acid_rain_at(site.sq)
        || crate::courts::site_is_disabled(state, site)
        || !site_can_move(state, site)
    {
        return 0;
    }

    let terrain = state.terrain_masks();
    let reach = if diagonal { nearby_mask(site.sq, terrain.wrap) } else { adjacent_mask(site.sq, terrain.wrap) };
    let candidates = reach & terrain.void;
    let mut legal = candidates;
    for dest in crate::ecs::geometry::squares(candidates) {
        let remaining_voids = (terrain.void & !bit(dest)) | bit(site.sq);
        if !preserves_void(state, terrain, remaining_voids, |sq| if sq == site.sq { dest } else { sq }) {
            legal &= !bit(dest);
        }
    }
    legal
}

pub(crate) fn offer_flight(
    state: &GameState,
    player: PlayerId,
    site: &Site,
    out: &mut Vec<Action>,
) {
    for dest_sq in crate::ecs::geometry::squares(flight_destinations(state, player, site)) {
        out.push(Action::ActivateSite { sq: site.sq, target: SiteTarget::Destination(dest_sq) });
    }
}

pub(crate) fn fly_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    source_sq: u8,
    dest_sq: u8,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let mut site = state
        .sites
        .get(usize::from(source_sq))
        .copied()
        .flatten()
        .ok_or("no flying site")?;
    if usize::from(dest_sq) >= NUM_SQUARES
        || flight_destinations(state, player, &site) & bit(dest_sq) == 0
    {
        return Err("illegal flight destination");
    }
    let reactions = crate::sites::rules::vindictive_reactions(state, player, bit(source_sq));
    site.cloud_city_flew_turn = Some(state.turn);
    site.sq = dest_sq;
    state.sites[usize::from(source_sq)] = None;
    state.sites[usize::from(dest_sq)] = Some(site);

    let mut destinations = [None; NUM_SQUARES];
    destinations[usize::from(source_sq)] = Some(dest_sq);
    shift_occupants(state, &destinations, Some(dest_sq), Some(source_sq));
    if TRACE {
        trace.push(TraceHit {
            card: site.card,
            controller: player,
            hook_kind: HookKind::Activate,
        });
        trace.push(TraceHit {
            card: site.card,
            controller: player,
            hook_kind: HookKind::SiteShift {
                from: source_sq,
                to: dest_sq,
                actor: player,
            },
        });
    }
    crate::sites::rules::resolve_vindictive::<TRACE>(
        state,
        player,
        &reactions,
        3,
        HookKind::SiteMoved,
        trace,
    );
    check_state_based_with::<TRACE, R>(state, registry, trace);
    Ok(())
}

pub(crate) fn exchange_destinations(state: &GameState, source: &Site, diagonal: bool) -> u32 {
    if !site_can_move(state, source) {
        return 0;
    }
    let wrap = state.edges_connected();
    let adjacent = if diagonal { nearby_mask(source.sq, wrap) & !bit(source.sq) } else { adjacent_mask(source.sq, wrap) };
    state.sites.iter().flatten().fold(0, |mask, dest| {
        if adjacent & bit(dest.sq) != 0
            && site_can_move(state, dest)
            && swap_preserves_void(state, source.sq, dest.sq)
        {
            mask | bit(dest.sq)
        } else {
            mask
        }
    })
}

pub(crate) fn swap_sites<const TRACE: bool>(
    state: &mut GameState,
    source: Site,
    destination: Site,
    actor: PlayerId,
    trace: &mut Vec<TraceHit>,
) {
    let mut destinations = [None; NUM_SQUARES];
    destinations[usize::from(source.sq)] = Some(destination.sq);
    destinations[usize::from(destination.sq)] = Some(source.sq);
    rearrange::<TRACE>(state, &destinations, actor, trace);
}

/// Commit a permutation of occupied site squares without treating the
/// occupants as crossing borders or entering new sites.
pub(crate) fn rearrange<const TRACE: bool>(
    state: &mut GameState,
    destinations: &[Option<u8>; NUM_SQUARES],
    actor: PlayerId,
    trace: &mut Vec<TraceHit>,
) {
    let changed = destinations.iter().enumerate().fold(0, |mask, (from, to)| {
        if to.is_some() { mask | bit(from as u8) } else { mask }
    });
    if changed == 0 {
        return;
    }
    let reactions = crate::sites::rules::vindictive_reactions(state, actor, changed);
    let sites = state.sites;
    for (from, &to) in destinations.iter().enumerate() {
        let Some(to) = to else { continue };
        let site = sites[from].expect("validated moving site");
        state.sites[usize::from(to)] = Some(Site { sq: to, ..site });
        if TRACE {
            trace.push(TraceHit {
                card: site.card,
                controller: site.controller,
                hook_kind: HookKind::SiteShift {
                    from: site.sq,
                    to,
                    actor,
                },
            });
        }
    }
    shift_occupants(state, destinations, None, None);
    crate::sites::rules::resolve_vindictive::<TRACE>(
        state,
        actor,
        &reactions,
        3,
        HookKind::SiteMoved,
        trace,
    );
}

pub(crate) fn shift_occupants(
    state: &mut GameState,
    destinations: &[Option<u8>; NUM_SQUARES],
    filled: Option<u8>,
    vacated: Option<u8>,
) {
    // Each activation belongs to the moving site, even when its old square
    // immediately receives another site during an exchange.
    let shifted = |mask| crate::ecs::geometry::squares(mask).fold(0, |out, sq| {
        out | bit(destinations[usize::from(sq)].unwrap_or(sq))
    });
    state.site_modifiers.site_ability_used_turn = shifted(state.site_modifiers.site_ability_used_turn);
    state.site_triggers.site_ability_used_turn = shifted(state.site_triggers.site_ability_used_turn);
    state.site_modifiers.dark_alley_used = shifted(state.site_modifiers.dark_alley_used);
    for (sq, _) in &mut state.site_modifiers.dark_alley_first {
        *sq = destinations[usize::from(*sq)].unwrap_or(*sq);
    }
    state.site_modifiers.dread_thicket_used = shifted(state.site_modifiers.dread_thicket_used);
    let oversized = state
        .units
        .iter()
        .enumerate()
        .fold(0, |mask, (index, unit)| {
            mask | (u64::from(!crate::ecs::geometry::rides_site(unit)) << index)
        });
    // Oversized units keep their footprint, including anything they carry.
    let live = (1u64 << state.units.len()) - 1;
    let anchored = state.realm.with_riders(oversized, live);
    for (index, unit) in state.units.iter_mut().enumerate() {
        if crate::ecs::geometry::rides_site(unit)
            && let Some(crate::ecs::geometry::Footprint::Expanding { above, below }) = &mut unit.footprint
        {
            *above = shifted(*above);
            *below = shifted(*below);
        }
        if Some(unit.sq) == filled && unit.region == Region::Void {
            unit.region = Region::Surface;
        } else if anchored & (1 << index) == 0
            && unit.region != Region::Void
            && let Some(to) = destinations[usize::from(unit.sq)]
        {
            unit.sq = to;
        } else if Some(unit.sq) == vacated {
            unit.region = Region::Void;
            unit.burrowed_safely = false;
        }
    }
    if oversized != 0 {
        for index in 0..state.units.len() {
            let unit = state.units[index];
            if let Some(parent) = unit.carried_by.and_then(|id| state.unit_index(id)) {
                let carrier = &state.units[parent];
                if !crate::ecs::geometry::units_share_location(state, &unit, carrier) {
                    state.units[index].carried_by = None;
                }
            }
        }
    }
    for aura in &mut state.realm.auras {
        if aura.sq_mask.is_power_of_two()
            && let Some(Some(to)) = destinations.get(aura.sq_mask.trailing_zeros() as usize)
        {
            state.site_modifiers.record_aura_shift(aura, bit(*to));
            aura.sq_mask = bit(*to);
        }
    }
    for index in 0..state.artifacts.len() {
        let artifact = state.artifacts[index];
        if let Some(parent) = artifact.carried_by.and_then(|id| state.unit_index(id)) {
            let carrier = &state.realm.units[parent];
            if carrier.footprint.is_none() {
                state.realm.artifacts[index].sq = carrier.sq;
                state.artifacts[index].region = carrier.region;
            } else if crate::ecs::geometry::rides_site(carrier) {
                let sq = destinations[usize::from(artifact.sq)].filter(|_| artifact.region != Region::Void).unwrap_or(artifact.sq);
                state.realm.artifacts[index].sq = sq;
                state.artifacts[index].region = crate::ecs::geometry::part_region(state, artifact.region, sq);
            } else if Some(artifact.sq) == vacated
                || state.sites[usize::from(artifact.sq)].is_some()
            {
                // The Rift Valley placement fills its temporary seam after the shift.
                state.artifacts[index].region =
                    crate::ecs::geometry::held_region(state, carrier, &artifact);
            }
        } else if Some(artifact.sq) == filled && artifact.region == Region::Void {
            state.artifacts[index].region = Region::Surface;
        } else if artifact.region != Region::Void
            && let Some(to) = destinations[usize::from(artifact.sq)]
        {
            state.artifacts[index].sq = to;
        }
    }
    crate::catalog::collection_access::on_sites_moved(state, destinations);
    if oversized != 0 {
        crate::catalog::cage::release_separated(state, None);
    }
}
