//! Simultaneous triggers from one or more minions entering the realm.

use crate::cards::CardId;
use crate::ecs::{geometry, site_genesis::Occurrence};
use crate::effects::{ScriptRegistry, TraceHit};
use crate::engine::Action;
use crate::grid::{Loc, Region};
use crate::movement::{Acting, PrintedSiteMovement};
use crate::state::{GameState, PlayerId, Unit};
use crate::turn::order::TriggerOrder;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Trigger {
    Genesis { unit_id: u16, card: CardId },
    Site { unit_id: u16, source: Occurrence, region: Region, granted: Option<i16>, acting: Acting },
}

impl Trigger {
    pub(crate) fn action(self) -> Action {
        match self {
            Self::Genesis { unit_id, .. } => Action::OrderGenesis { unit_id },
            Self::Site { unit_id, source, granted, .. } =>
                Action::OrderSummonSite { unit_id, sq: source.sq, granted: granted.is_some() },
        }
    }

    pub(crate) fn run<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) -> bool {
        match self {
            Self::Genesis { unit_id, card } => {
                if let Some(index) = state.unit_index(unit_id) {
                    let unit = state.units[index];
                    if unit.card == card {
                        crate::engine::minion_genesis::<TRACE, R>(state, unit, registry, trace);
                    }
                }
                false
            }
            Self::Site { unit_id, source, region, granted, acting } => {
                let Some(site) = source.find(state).filter(|site| !site.is_rubble) else { return false };
                let Some(index) = state.unit_index(unit_id) else {
                    // Only its source's departure cancels an event. The entrant's death doesn't.
                    if granted.is_none() && acting != Acting::Watchers && !state.site_is_silenced(site.sq) {
                        crate::catalog::site_modifiers::act_without_entrant(state, site);
                        crate::catalog::site_triggers::act_without_entrant(state, site, unit_id);
                    }
                    return false;
                };
                let to = Loc { sq: site.sq, region };
                // An earlier event moved it on. What the site does to the entrant is already on the
                // storyline. The cards that would meet it here no longer can.
                let here = geometry::occupies(state, &state.units[index], to);
                if !here && acting == Acting::Watchers {
                    return false;
                }
                let acting = if here { acting } else { Acting::Site };
                if let Some(damage) = granted {
                    crate::catalog::druid::resolve_declared_site_entry::<TRACE, R>(state, site, unit_id, to, damage, registry, trace);
                    return true;
                }
                crate::movement::fire_printed_site_movement::<TRACE, R>(
                    state,
                    site,
                    crate::movement::SiteVisit::entry(unit_id, to, true).only(acting),
                    registry,
                    trace,
                ) == PrintedSiteMovement::Damage
            }
        }
    }
}

pub(crate) type Orders = [TriggerOrder<Trigger, 4>; 2];

/// Project each occurrence onto the sites it entered. The two bitsets
/// distinguish no enemy, one enemy and multiple enemies at each square.
fn grouped_sites(state: &GameState, entries: impl Iterator<Item = (u8, u32)>) -> u32 {
    let mut seen = 0;
    let mut grouped = 0;
    for (controller, entered) in entries {
        for sq in geometry::squares(entered) {
            if state.sites[sq as usize].is_some_and(|site| site.controller != controller) {
                let bit = crate::grid::bit(sq);
                grouped |= seen & bit;
                seen |= bit;
            }
        }
    }
    grouped
}

fn grouped_enemies(state: &GameState, units: &[u16]) -> u32 {
    if units.len() < 2 { return 0; }
    grouped_sites(state, units.iter().filter_map(|&id| {
        let unit = &state.units[state.unit_index(id)?];
        Some((unit.controller, geometry::occupied_squares(unit)))
    }))
}

/// Read the committed footprint, including rotation, before resolving any
/// arrival. A portion that stayed on the site is not a new entrant.
pub(crate) fn grouped_moves(state: &GameState, moves: &crate::movement::ForcedMoves) -> u32 {
    if moves.len() < 2 { return 0; }
    grouped_sites(state, moves.iter().map(|(before, to)| {
        let occupied = if before.footprint.is_none() {
            crate::grid::bit(to.sq)
        } else {
            state.unit_index(before.id).map_or_else(
                || geometry::square_mask(before.footprint, to.sq),
                |i| geometry::occupied_squares(&state.units[i]),
            )
        };
        (before.controller, occupied & !geometry::occupied_squares(before))
    }))
}

/// The player whose card, other than the site itself, watches `unit` enter `site`:
/// a Giant Shark, Peace Offering or an aura on the site.
fn watcher(state: &GameState, site: crate::state::Site, unit: &Unit, at: Loc) -> Option<PlayerId> {
    use crate::generated_cards::{SPIRIT_MINION_TYPE, UNDEAD_MINION_TYPE};
    use crate::generated_rule_permissions::{ChangeControl::MayGiveToHostForNextTurnTruce, TerrainRule};
    if let Some(player) = crate::movement::pursuit::hunter(state, unit.id, at) {
        return Some(player);
    }
    if unit.is_avatar || state.unit_ignores_site_abilities(unit) {
        return None;
    }
    if matches!(unit.card.change_control(), Some(MayGiveToHostForNextTurnTruce { .. }))
        && unit.controller != site.controller
        && !unit.silenced
        && !unit.is_disabled()
    {
        return Some(unit.controller);
    }
    state.auras.iter().find(|aura| {
        aura.sq_mask & crate::grid::bit(at.sq) != 0
            && !crate::ecs::forms::aura_is_silenced(state, aura)
            && match aura.card.terrain_rule() {
                Some(TerrainRule::SummonSpiritWithChargeAndReturn) =>
                    state.belongs_to(unit, SPIRIT_MINION_TYPE)
                        && crate::ecs::forms::aura_controller(state, aura) == unit.controller,
                Some(TerrainRule::SubmergeOnWaterEntryAndReturn) => state.terrain_masks().water & crate::grid::bit(at.sq) != 0,
                Some(TerrainRule::BurrowSpiritOrUndeadOnLand) =>
                    at.region == crate::grid::Region::Surface && state.belongs_to(unit, SPIRIT_MINION_TYPE | UNDEAD_MINION_TYPE),
                _ => false,
            }
    }).map(|aura| crate::ecs::forms::aura_controller(state, aura))
}

/// Whether `site` asks its controller something when `unit` enters.
fn asks(state: &GameState, site: crate::state::Site, unit: &Unit) -> bool {
    use crate::sites::rules::SiteTrigger;
    !unit.is_avatar && match site.card.site_trigger() {
        Some(SiteTrigger::OnSummonKillNearbyEnemyBeast { .. }) => unit.controller == site.controller,
        Some(SiteTrigger::OnUndeadEntryPushAnotherOneStep) =>
            state.belongs_to(unit, crate::generated_cards::UNDEAD_MINION_TYPE),
        _ => false,
    }
}

/// Build one trigger window for the entry, unless only the site acts and the
/// ordinary entry path handles it.
pub(crate) fn capture<R: ScriptRegistry>(
    state: &GameState, units: &[u16], registry: &R,
) -> (Option<Orders>, u32) {
    let grouped = grouped_enemies(state, units);
    let mut needs_site_settlement = units.iter().any(|&id| {
        state.unit_index(id).is_some_and(|i| state.units[i].footprint.is_some())
    });
    let mut orders: Orders = Default::default();
    let mut count = 0;
    let mut site_trigger = false;
    let mut watched = false;
    for &unit_id in units {
        let Some(index) = state.unit_index(unit_id) else { continue };
        let unit = &state.units[index];
        if has_genesis(unit, registry) {
            orders[usize::from(unit.controller)].push(Trigger::Genesis { unit_id, card: unit.card });
            count += 1;
        }
        for at in geometry::locations(state, unit) {
            let Some(site) = state.sites[usize::from(at.sq)].filter(|site| !site.is_rubble) else {
                continue;
            };
            let source = site.into();
            // The entry path visits only a unit's anchor, and so do the cards that watch for it.
            let watcher = (at.sq == unit.sq).then(|| watcher(state, site, unit, at)).flatten();
            let ignores_sites = state.unit_ignores_site_abilities(unit);
            let mut push = |player: PlayerId, granted, acting| {
                orders[usize::from(player)].push(Trigger::Site { unit_id, source, region: at.region, granted, acting });
                count += 1;
            };
            if !ignores_sites
                && let Some(damage) = crate::catalog::druid::site_entry_damage(state, site, unit_id, None, at)
            {
                push(site.controller, Some(damage), Acting::Site);
                needs_site_settlement = true;
                site_trigger = true;
            }
            let damage = registry.site_movement_damage(site.card)
                .is_some_and(|damage| damage(state, site, unit_id, None, at).is_some());
            let immediate = registry.site_movement(site.card).is_some()
                && crate::hooks::movement::applies(state, site, unit, at);
            let lone = matches!(
                site.card.site_trigger(),
                Some(crate::sites::rules::SiteTrigger::FirstLoneEnemyDiscardOrStrike { .. })
            )
                && site.controller != unit.controller
                && (grouped | state.site_triggers.troll_bridge_triggered_turn) & crate::grid::bit(at.sq) == 0;
            let site_acts = !ignores_sites && !state.site_is_silenced(site.sq)
                && (damage || immediate || lone
                    || crate::catalog::site_modifiers::acts_on_entry(site, unit)
                    || (at.sq == unit.sq && asks(state, site, unit)));
            needs_site_settlement |= site_acts && damage;
            // Its place among the other triggers can't change whom a Dark Alley hides.
            let hides = matches!(site.card.site_modifier(), Some(crate::sites::rules::SiteModifier::FirstEntryStealth));
            watched |= watcher.is_some();
            site_trigger |= site_acts && !(hides && at.sq == unit.sq);
            match watcher {
                // 1 player's cards act together. The players' cards act in turn.
                Some(player) if !site_acts => push(player, None, Acting::Watchers),
                Some(player) if player == site.controller => push(player, None, Acting::Everyone),
                Some(player) => {
                    push(player, None, Acting::Watchers);
                    push(site.controller, None, Acting::Site);
                }
                None if site_acts => push(site.controller, None, Acting::Everyone),
                None => {}
            }
        }
    }
    // The other player's triggers come before the marks that the entrants gain.
    let before_marks = !orders[usize::from(1 - state.active_player)].remaining().is_empty()
        && units.iter().any(|&id| crate::summon::gained_marks(state, id));
    ((watched || before_marks || (site_trigger && (count > 1 || needs_site_settlement))).then_some(orders), grouped)
}

// These Genesis operations take part in the shared arrival window. Discover
// them from their native rules even when the public CardIr has no summary.
// Other entry handlers may resolve outside this window.
fn ordered_genesis(card: CardId) -> bool {
    use crate::catalog::{minion_entry::MinionEntryRule, minion_triggers::MinionTriggerRule};
    use crate::generated_rule_permissions::{Burst, resolution::{Choice, Outcome, Program}};
    use crate::summon::unit_genesis::UnitGenesis;

    matches!(card.burst(), Some(Burst::SacrificeSiteOnEntry { .. }))
        || matches!(card.unit_genesis(), Some(UnitGenesis::KillOtherMinions | UnitGenesis::DamageOtherUnits { .. }))
        || matches!(card.minion_entry_rule(), Some(MinionEntryRule::GenesisBounceAdjacentEvilMinion))
        || matches!(card.minion_trigger_rule(), Some(MinionTriggerRule::GenesisMayDamageAdjacent { .. }))
        || matches!(card.genesis_program(), Some(Program::Select(Choice {
            outcome: Outcome::Untap | Outcome::Kill | Outcome::Damage(_) | Outcome::Ward, ..
        })))
}

pub(crate) fn has_genesis<R: ScriptRegistry>(unit: &Unit, registry: &R) -> bool {
    !unit.is_animist_spirit() && !unit.silenced && !unit.is_disabled()
        && (registry.genesis(unit.card).is_some()
            || matches!(unit.card.entry_choice(),Some(crate::generated_rule_permissions::EntryChoice::StealthNearbyAlly{..}|crate::generated_rule_permissions::EntryChoice::StitchFromOneCemetery{..}))
            || ordered_genesis(unit.card)
            || crate::generated_effects::genesis_handler::<false, R>(unit.card).is_some()
            || unit.card.reveal_genesis().is_some()
            || crate::catalog::minion_genesis::has_genesis(unit.card)
            || unit.card.entry_hand_or_control().is_some()
            || matches!(unit.card.entry_choice(),Some(crate::generated_rule_permissions::EntryChoice::CastOrdinaryMagicAndBanish{..}))
            || crate::search::has_genesis(unit.card)
            || crate::catalog::genesis_zones::has_genesis(unit.card)
            || !crate::generated_effects::CARD_IR[unit.card.0 as usize].genesis.is_empty()
            || unit.card.site_exchange().is_some() || matches!(unit.card.entry_choice(),Some(crate::generated_rule_permissions::EntryChoice::StealRandomSpellUntilDeparture{..})))
}

pub(crate) fn chooser(orders: &mut Orders, active: PlayerId) -> Option<PlayerId> {
    crate::turn::order::storyline_order(active).into_iter()
        .find(|&player| !orders[usize::from(player)].complete_if_forced())
}

#[cfg(test)]
mod tests {
    use crate::cards::card_by_name;
    use crate::effects::{NoopRegistry, summon_token_at};
    use crate::engine::{Action, DeckSpec, HandChoice, apply_action_without_hooks, create_game_with_first};
    use crate::grid::Region;
    use crate::state::{Phase, Site};
    use crate::summon::EntryBatch;

    #[derive(Clone, Copy, Debug)]
    enum Path { Summon, Teleport, Displace }

    #[test]
    fn native_genesis_competes_with_the_site_without_a_summary() {
        let card = |name| card_by_name(name).unwrap();
        let deck = || DeckSpec {
            avatar: card("Sorcerer"), spellbook: vec![], atlas: vec![], collection: vec![],
        };
        let mut base = create_game_with_first([deck(), deck()], 42, 0);
        base.phase = Phase::Main;
        base.turn = 5;
        base.sites[2] = Some(Site::played(card("Troll Bridge"), 1, 2));
        for name in [
            "Death Dealer", "Flayer", "Static Servant", "King Krakalak", "Town Priest",
            "Vile Imp", "Helpful Hob", "Lava Elemental", "Mage Slayer", "Monster Hunter",
            "Kissers of Wounds",
        ] {
            assert!(super::ordered_genesis(card(name)), "{name}");
            let mut state = base.clone();
            let id = summon_token_at(&mut state, name, 0, 2, Region::Surface).unwrap();
            let orders = super::capture(&state, &[id], &NoopRegistry).0.expect(name);
            assert!(matches!(orders[0].remaining(), [super::Trigger::Genesis { unit_id, .. }] if *unit_id == id), "{name}");
            assert!(matches!(orders[1].remaining(), [super::Trigger::Site { .. }]), "{name}");

            let index = state.unit_index(id).unwrap();
            state.units[index].silenced = true;
            assert!(super::capture(&state, &[id], &NoopRegistry).0.is_none(), "{name}");
        }
        for name in ["Foot Soldier", "Grief Larvae", "Hellstar", "Mesmer Demon", "Heretics of Seth"] {
            assert!(!super::ordered_genesis(card(name)), "{name}");
        }
    }

    #[test]
    fn arrival_batches_match_lean_for_both_site_controllers() {
        use crate::grid::Loc;
        use crate::state::UNIT_CAPACITY;

        let card = |name| card_by_name(name).unwrap();
        let deck = || DeckSpec {
            avatar: card("Sorcerer"), spellbook: vec![], atlas: vec![], collection: vec![],
        };
        let mut base = create_game_with_first([deck(), deck()], 42, 0);
        base.phase = Phase::Main;
        base.turn = 5;
        for sq in [7, 8] {
            base.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
        }
        let cases = include_str!("../../verification/arrivals.txt");
        assert_eq!(cases.lines().count(), 4 * 6usize.pow(3));
        for (index, line) in cases.lines().enumerate() {
            let (input, expected) = line.split_once(' ').unwrap();
            let [left, right, x, y, z] = std::array::from_fn(|i| input.as_bytes()[i] - b'0');
            let key = [x, y, z].into_iter().fold(usize::from(2 * left + right), |n, u| n * 6 + usize::from(u));
            assert_eq!(key, index, "missing or repeated case {line}");
            let mut state = base.clone();
            for (sq, owner) in [(2, left), (3, right)] {
                state.sites[sq] = Some(Site::played(card("Troll Bridge"), owner, sq as u8));
            }
            let mut batch = EntryBatch::default();
            let mut destinations = [None; UNIT_CAPACITY];
            let mut selected = 0u64;
            let ids = [x, y, z].map(|code| {
                let sq = if code < 4 { 2 } else { 3 };
                let from = if code < 2 { sq } else { sq + 5 };
                let id = summon_token_at(&mut state, "Foot Soldier", code % 2, from, Region::Surface).unwrap();
                if code >= 2 {
                    let slot = state.unit_index(id).unwrap();
                    destinations[slot] = Some(Loc { sq, region: Region::Surface });
                    selected |= 1 << slot;
                    batch.push(id);
                }
                id
            });
            let moves = crate::ecs::relocate::plan_unit_displacements(&mut state, &destinations, selected)
                .unwrap().commit();
            let entrants: Vec<_> = moves.iter().map(|(before, _)| before.id).collect();
            let expected_ids: Vec<_> = ids.into_iter().zip([x, y, z])
                .filter_map(|(id, code)| (code >= 2).then_some(id)).collect();
            assert_eq!(entrants, expected_ids, "{line}");
            let [group2, victim2, group3, victim3] = std::array::from_fn(|i| expected.as_bytes()[i] - b'0');
            assert_eq!(super::grouped_enemies(&state, &entrants),
                u32::from(group2) << 2 | u32::from(group3) << 3, "{line}");
            for active in 0..=1 {
                for policy in 0u8..4 {
                    let discards = |player: u8| policy & (1 << player) != 0;
                    for path in [Path::Summon, Path::Teleport, Path::Displace] {
                        let mut branch = state.clone();
                        branch.active_player = active;
                        for player in &mut branch.players {
                            player.hand = vec![card("Zap!"); 2];
                        }
                        let mut trace = Vec::new();
                        match path {
                            Path::Summon => batch.clone().resume::<false, _>(&mut branch, &NoopRegistry, &mut trace),
                            Path::Teleport => crate::catalog::cage::Arrivals::new(moves.clone())
                                .resume::<false, _>(&mut branch, &NoopRegistry, &mut trace),
                            Path::Displace => crate::movement::spell::AfterFire::start::<false, _>(
                                moves.clone(), Some(crate::movement::spell::AfterFireTail::Cohort),
                                &mut branch, &NoopRegistry, &mut trace,
                            ),
                        }
                        // At most two declarations followed by two discard decisions.
                        for _ in 0..4 {
                            if !branch.has_pending_response() { break; }
                            let player = branch.action_seat();
                            let mut options = crate::actions::expand_actions_without_hooks(&branch, player);
                            if active == 1 { options.reverse(); }
                            let reply = if discards(player) { Action::discard(0) } else { Action::ChooseHandCard { choice: HandChoice::DeclineDiscard } };
                            let action = options.into_iter().find(|a| *a == reply
                                || matches!(a, Action::OrderSummonSite { .. })).expect(line);
                            apply_action_without_hooks(&mut branch, player, action).expect(line);
                        }
                        assert!(!branch.has_pending_response(), "{path:?} {line}");
                        let spent = u32::from(victim2 < 3) << 2 | u32::from(victim3 < 3) << 3;
                        assert_eq!(branch.site_triggers.troll_bridge_triggered_turn, spent, "{path:?} {line}");
                        let mut hand = [2usize; 2];
                        for (slot, id) in ids.into_iter().enumerate() {
                            let seat = [x, y, z][slot] % 2;
                            let discard = discards(seat);
                            let hit = [victim2, victim3].contains(&(slot as u8));
                            assert_eq!(branch.unit_index(id).is_none(), hit && !discard, "{path:?} {line} slot {slot}");
                            if hit && discard {
                                hand[usize::from(seat)] -= 1;
                            }
                        }
                        assert_eq!(branch.players.each_ref().map(|p| p.hand.len()), hand, "{path:?} {line}");
                    }
                }
            }
        }
    }

    #[test]
    fn bridge_counts_newly_occupied_portions_instead_of_anchors() {
        use crate::ecs::geometry::Footprint;
        use crate::grid::Loc;
        use crate::movement::RelocationHooks;
        use crate::state::UNIT_CAPACITY;
        let card = |name| card_by_name(name).unwrap();
        let deck = || DeckSpec {
            avatar: card("Sorcerer"), spellbook: vec![], atlas: vec![], collection: vec![],
        };
        let mut state = create_game_with_first([deck(), deck()], 42, 0);
        state.phase = Phase::Main;
        state.turn = 5;
        for sq in [2, 3, 7, 8] {
            let site = if sq == 3 { "Troll Bridge" } else { "Valley" };
            state.sites[sq] = Some(Site::played(card(site), 1, sq as u8));
        }
        let at = |sq| Loc { sq, region: Region::Surface };
        let wide = summon_token_at(&mut state, "Foot Soldier", 0, 7, Region::Surface).unwrap();
        let slot = state.unit_index(wide).unwrap();
        state.units[slot].footprint = Some(Footprint::Horizontal);
        let mut pair = state.clone();
        let other = summon_token_at(&mut pair, "Foot Soldier", 0, 8, Region::Surface).unwrap();
        let mut dest = [None; UNIT_CAPACITY];
        dest[slot] = Some(at(2));
        let other_slot = pair.unit_index(other).unwrap();
        dest[other_slot] = Some(at(3));
        let moves = crate::ecs::relocate::plan_unit_displacements(&mut pair, &dest, (1 << slot) | (1 << other_slot)).unwrap().commit();
        crate::catalog::cage::Arrivals::new(moves).resume::<false, _>(&mut pair, &NoopRegistry, &mut Vec::new());
        assert!(!pair.has_pending_response(), "two enemy units entered square 3");
        assert_eq!(pair.site_triggers.troll_bridge_triggered_turn, 0);

        state.relocate_unit(slot, 2, Region::Surface, true);
        let mut hooks = RelocationHooks::for_step(&mut state, wide, at(7), at(2), true).unwrap();
        hooks.advance::<false, _>(&mut state, &NoopRegistry, &mut Vec::new());
        assert_eq!(state.site_triggers.troll_bridge_triggered_turn, 1 << 3);
        apply_action_without_hooks(&mut state, 0, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard }).unwrap();
        assert!(state.unit_index(wide).is_none());
    }

    #[test]
    fn simultaneous_enemy_summons_are_grouped_per_site() {
        let card = |name| card_by_name(name).unwrap();
        let deck = || DeckSpec {
            avatar: card("Sorcerer"), spellbook: vec![], atlas: vec![], collection: vec![],
        };
        let mut state = create_game_with_first([deck(), deck()], 42, 0);
        state.phase = Phase::Main;
        state.turn = 5;
        for sq in [2, 3] {
            state.sites[sq] = Some(Site::played(card("Troll Bridge"), 1, sq as u8));
        }
        let mut batch = EntryBatch::default();
        let [a, b, lone] = [2, 2, 3].map(|sq| {
            let id = summon_token_at(&mut state, "Foot Soldier", 0, sq, Region::Surface).unwrap();
            batch.push(id);
            id
        });
        batch.resume::<false, _>(&mut state, &NoopRegistry, &mut Vec::new());
        apply_action_without_hooks(&mut state, 0, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard }).unwrap();
        assert!(state.unit_index(lone).is_none());
        assert!(state.unit_index(a).is_some() && state.unit_index(b).is_some());
        assert!(!state.has_pending_response());
        assert_eq!(state.site_triggers.troll_bridge_triggered_turn, 1 << 3);
    }
}
