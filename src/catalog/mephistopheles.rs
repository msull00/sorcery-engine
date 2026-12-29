//! The same activated ability works on the replacement Avatar and on
//! Mephistopheles summoned directly as a minion.
use crate::cards::{CardId, CardType};
use crate::effects::{ScriptRegistry, TraceHit};
use crate::engine::{Action, finish_minion_entry};
use crate::grid::{Loc, Region, adjacent_area, bit};
use crate::state::{GameState, PlayerId, Unit};
use crate::summon::MinionEntry;

fn available(unit: &Unit, player: PlayerId) -> bool {
    unit.controller == player
        && unit.card.summons_evil_from_hand()
        && !unit.is_disabled()
        && !unit.silenced
        && !unit.marked_for_death
        && unit.turn_actions & Unit::ACTIVATED == 0
}

fn destinations(state: &GameState, source: &Unit, card: CardId) -> [u32; 4] {
    let def = card.def();
    if def.cast_type() != CardType::Minion || !state.evil_in_hand(source.controller, card) {
        return [0; 4];
    }
    let adjacent = adjacent_area(source.sq, state.edges_connected());
    let terrain = state.terrain_masks();
    let mut masks = crate::casting::minion::effect_locations(state, source.controller, card, &terrain);
    masks[Region::Void as usize] = 0;
    masks.map(|m| m & adjacent)
}

pub(crate) fn offer(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    if state.next_id == 0 || state.units.is_full() {
        return;
    }
    for source in state.units.iter().filter(|u| available(u, player)) {
        for (hand_idx, &card) in state.players[player as usize].hand.iter().enumerate() {
            for (region, mask) in crate::casting::minion::REGIONS
                .into_iter()
                .zip(destinations(state, source, card))
            {
                for sq in crate::ecs::geometry::squares(mask) {
                    out.push(Action::SummonEvil {
                        source_id: source.id,
                        hand_idx,
                        dest: Loc { sq, region },
                    });
                }
            }
        }
    }
}

pub(crate) fn summon<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
    hand_idx: usize,
    dest: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let illegal = "illegal Mephistopheles summon";
    let slot = state.unit_index(source_id).ok_or(illegal)?;
    let source = &state.units[slot];
    let card = *state.players[player as usize]
        .hand
        .get(hand_idx)
        .ok_or(illegal)?;
    if !available(source, player)
        || dest.sq as usize >= state.sites.len()
        || destinations(state, source, card)[dest.region as usize] & bit(dest.sq) == 0
    {
        return Err(illegal);
    }
    let entry = MinionEntry::prepare(state, card, player, player, dest).map_err(|_| illegal)?;
    state.units[slot].turn_actions |= Unit::ACTIVATED;
    state.units[slot].interact();
    state.players[player as usize].remove_hand_card(hand_idx);
    // The ability summons directly. It never pays spell costs or fires cast hooks.
    let blocked = crate::summon::order_banishes(state, dest);
    if let Some(id) = entry.enter(state, blocked) {
        finish_minion_entry::<TRACE, R>(state, id, registry, trace);
    }
    Ok(())
}
