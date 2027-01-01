//! Order simultaneous triggers on summon and on entering sites during movement.

use crate::cards::CardId;
use crate::ecs::{geometry, site_genesis::Occurrence};
use crate::effects::{ScriptRegistry, TraceHit};
use crate::engine::{Action, ChoicePurpose};
use crate::grid::{Loc, Region};
use crate::movement::{Acting, PrintedSiteMovement, pursuit};
use crate::state::{GameState, PlayerId, Unit};
use crate::turn::order::TriggerOrder;

mod target;
pub(crate) use target::{bind, next_targets};
use target::Binding;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum Trigger {
    Hunt(pursuit::Trigger),
    EntryKeyword(crate::summon::HeldMarks),
    Genesis {
        unit_id: u16, card: CardId,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        binding: Option<Binding>,
    },
    GrantedGenesis {
        unit_id: u16, card: CardId, deathrite: bool,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        binding: Option<Binding>,
    },
    Aura(crate::catalog::site_modifiers::EntryAura),
    Moved { source: Occurrence, visit: crate::movement::SiteVisit },
    /// What a unit leaves at the location it moved from.
    Trail { unit_id: u16, token: CardId, from: Loc },
    /// One of several minions that left the site together.
    Left { source: Occurrence, unit_id: u16 },
    Site {
        unit_id: u16, source: Occurrence, region: Region, granted: Option<i16>, acting: Acting,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        binding: Option<Binding>,
    },
}

pub(crate) fn pursuit_purpose(order: &TriggerOrder<Trigger, 4>) -> Option<ChoicePurpose> {
    pursuit::order_purpose(order.remaining().iter().filter_map(|trigger| match trigger {
        Trigger::Hunt(event) => Some(*event),
        _ => None,
    }))
}

impl Trigger {
    pub(crate) fn action(self, purpose: Option<ChoicePurpose>) -> Action {
        match self {
            Self::Hunt(event) => event.action(purpose),
            Self::EntryKeyword(held) => Action::OrderEntryKeyword { unit_id: held.unit },
            Self::Genesis { unit_id, .. } => Action::OrderGenesis { unit_id },
            Self::GrantedGenesis { unit_id, card, deathrite, .. } =>
                Action::OrderGrantedGenesis { unit_id, card, deathrite },
            Self::Aura(event) => event.action(),
            Self::Moved { source, visit } =>
                Action::OrderSummonSite { unit_id: visit.id, sq: source.sq, granted: false },
            Self::Trail { unit_id, .. } => Action::OrderPassiveEntry { unit_id },
            Self::Left { source, unit_id } =>
                Action::OrderSummonSite { unit_id, sq: source.sq, granted: false },
            Self::Site { unit_id, source, granted, .. } =>
                Action::OrderSummonSite { unit_id, sq: source.sq, granted: granted.is_some() },
        }
    }

    pub(crate) fn run<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) -> bool {
        match self {
            Self::EntryKeyword(held) => {
                held.resolve(state);
                false
            }
            Self::Hunt(event) => {
                event.resolve(state);
                false
            }
            Self::Genesis { unit_id, card, binding } => {
                if let Some(index) = state.unit_index(unit_id) {
                    let unit = state.units[index];
                    if unit.card == card {
                        target::resolve_genesis::<TRACE, R>(state, unit, binding, registry, trace);
                    }
                }
                false
            }
            Self::GrantedGenesis { unit_id, card, deathrite, binding } => {
                if let Some(unit) = state.live_unit(unit_id) {
                    let source = Unit { card, ..unit };
                    if deathrite {
                        state.with_answer(target::Binding::paid(binding), |state| {
                            crate::engine::fire_deathrite::<TRACE, R>(state, source, registry, trace);
                        });
                    } else {
                        target::resolve_genesis::<TRACE, R>(state, source, binding, registry, trace);
                    }
                }
                false
            }
            Self::Aura(event) => {
                event.resolve(state);
                false
            }
            Self::Moved { source, visit } => {
                let Some(site) = source.find(state).filter(|site| !site.is_rubble) else { return false };
                if state.unit_index(visit.id).is_none() {
                    crate::catalog::site_modifiers::act_without_entrant(state, site);
                    crate::catalog::site_triggers::act_without_entrant(state, site, visit.id);
                    return false;
                }
                crate::movement::fire_printed_site_movement::<TRACE, R>(
                    state, site, visit.only(Acting::Site), registry, trace,
                ) == PrintedSiteMovement::Damage
            }
            Self::Trail { unit_id, token, from } => {
                // "If a card leaves the realm, any of its events [...] are unable to resolve" (RB26.10 p. 31).
                if let Some(unit) = state.live_unit(unit_id) {
                    crate::effects::summon_token(state, token, unit.controller, from.sq, from.region);
                }
                false
            }
            Self::Left { source, unit_id } => {
                if let Some(site) = source.find(state) {
                    crate::catalog::site_triggers::on_minion_left_site(state, unit_id, site.sq);
                }
                false
            }
            Self::Site { unit_id, source, region, granted, acting, binding } => {
                let Some(site) = source.find(state).filter(|site| !site.is_rubble) else { return false };
                if let Some(binding) = binding {
                    let to = Loc { sq: site.sq, region };
                    if acting == Acting::Everyone
                        && state.live_unit(unit_id).is_some_and(|unit| geometry::occupies(state, &unit, to))
                    {
                        crate::movement::fire_printed_site_movement::<TRACE, R>(
                            state, site, crate::movement::SiteVisit::entry(unit_id, to, true).only(Acting::Watchers),
                            registry, trace,
                        );
                    }
                    target::resolve_site::<TRACE, R>(state, site, binding, registry, trace);
                    return false;
                }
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

/// The squares that several units of one move entered together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Together {
    /// Sites that several enemies entered.
    pub(crate) enemies: u32,
    /// Squares that several minions entered. The site's controller orders what it does to them.
    pub(crate) minions: u32,
}

/// Read the committed footprint, including rotation, before resolving any
/// arrival. A portion that stayed on the site is not a new entrant.
pub(crate) fn grouped_moves(state: &mut GameState, moves: &crate::movement::ForcedMoves) -> Together {
    if moves.len() < 2 { return Together::default(); }
    let entered: smallvec::SmallVec<[(Unit, u32); 4]> = moves.iter().map(|(before, to)| {
        let occupied = if before.footprint.is_none() {
            crate::grid::bit(to.sq)
        } else {
            state.unit_index(before.id).map_or_else(
                || geometry::square_mask(before.footprint, to.sq),
                |i| geometry::occupied_squares(&state.units[i]),
            )
        };
        (*before, occupied & !geometry::occupied_squares(before))
    }).collect();
    crate::catalog::site_modifiers::note_first_entrants(state, entered.iter().map(|(unit, squares)| (unit.id, *squares)));
    let (mut seen, mut minions) = (0, 0);
    for (_, squares) in entered.iter().filter(|(unit, _)| !unit.is_avatar) {
        minions |= seen & squares;
        seen |= squares;
    }
    Together { enemies: grouped_sites(state, entered.iter().map(|(unit, squares)| (unit.controller, *squares))), minions }
}

/// The player whose card, other than the site itself, watches `unit` enter `site`:
/// Peace Offering or an aura on the site.
fn watcher(state: &GameState, site: crate::state::Site, unit: &Unit, at: Loc) -> Option<PlayerId> {
    use crate::generated_cards::{SPIRIT_MINION_TYPE, UNDEAD_MINION_TYPE};
    use crate::generated_rule_permissions::{ChangeControl::MayGiveToHostForNextTurnTruce, TerrainRule};
    if unit.is_avatar {
        return None;
    }
    if matches!(unit.card.change_control(), Some(MayGiveToHostForNextTurnTruce { .. }))
        && unit.controller != site.controller
        && !unit.silenced
        && !unit.is_disabled()
    {
        return Some(unit.controller);
    }
    // Of 2 auras that do the same, the one whose player goes first acts.
    state.auras.iter().filter(|aura| {
        aura.sq_mask & crate::grid::bit(at.sq) != 0
            && !crate::ecs::forms::aura_abilities_suppressed(state, aura)
            && match aura.card.terrain_rule() {
                Some(TerrainRule::BurrowSpiritOrUndeadOnLand) =>
                    at.region == crate::grid::Region::Surface
                        && state.terrain_masks().land & crate::grid::bit(at.sq) != 0
                        && state.belongs_to(unit, SPIRIT_MINION_TYPE | UNDEAD_MINION_TYPE)
                        && crate::catalog::site_modifiers::aura_affects(state, unit, aura.card),
                _ => false,
            }
    }).map(|aura| crate::ecs::forms::aura_controller(state, aura)).max_by_key(|&player| player != state.active_player)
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
    let mut genesis_count = 0;
    let mut granted_genesis = false;
    let mut entry_keyword = false;
    let mut site_trigger = false;
    let mut watched = false;
    for &unit_id in units {
        let Some(index) = state.unit_index(unit_id) else { continue };
        let unit = &state.units[index];
        if has_genesis(unit, registry) {
            // Check targets at declaration, after provisional Stealth is withdrawn.
            orders[usize::from(unit.controller)].push(Trigger::Genesis { unit_id, card: unit.card, binding: None });
            genesis_count += 1;
            count += 1;
            if let Some(held) = crate::summon::entry_marks_for(state, unit) {
                orders[usize::from(unit.controller)].push(Trigger::EntryKeyword(held));
                entry_keyword = true;
            }
        }
        if !unit.is_animist_spirit() && !unit.silenced && !unit.is_disabled() {
            let repeat = crate::catalog::borrowed_abilities::deathrites_are_genesis(state, unit);
            if repeat || crate::abilities_layer::may_borrow(state, unit) {
                let grants = crate::abilities_layer::grant_occurrences(state, unit);
                for card in std::iter::once(unit.card).chain(grants) {
                    let source = Unit { card, ..*unit };
                    let mut grant = |deathrite| {
                        orders[usize::from(unit.controller)].push(Trigger::GrantedGenesis { unit_id, card, deathrite, binding: None });
                        granted_genesis = true;
                    };
                    if card != unit.card && has_genesis(&source, registry) {
                        grant(false);
                    }
                    // A combined Genesis & Deathrite fires just once on entry.
                    if repeat && !card.has_combined_genesis_deathrite()
                        && crate::resolution::death::has_deathrite(state, source, registry)
                    {
                        grant(true);
                    }
                }
            }
        }
        for event in crate::catalog::site_modifiers::entry_auras(state, unit, geometry::occupied_squares(unit), true) {
            orders[usize::from(event.player)].push(Trigger::Aura(event));
            watched = true;
            count += 1;
        }
        // Capture each hunter independently of the site. All occupied
        // portions enter together and can meet the same hunter only once.
        let mut hunters = smallvec::SmallVec::<[u16; 2]>::new();
        for at in geometry::locations(state, unit) {
            for event in pursuit::triggers(state, unit_id, at) {
                if !hunters.contains(&event.source) {
                    hunters.push(event.source);
                    orders[usize::from(event.player)].push(Trigger::Hunt(event));
                    watched = true;
                    count += 1;
                }
            }
            let Some(site) = state.sites[usize::from(at.sq)].filter(|site| !site.is_rubble) else {
                continue;
            };
            let source = site.into();
            let watcher = watcher(state, site, unit, at);
            let ignores_sites = state.unit_ignores_site_abilities(unit);
            let mut push = |player: PlayerId, granted, acting| {
                orders[usize::from(player)].push(Trigger::Site { unit_id, source, region: at.region, granted, acting, binding: None });
                count += 1;
            };
            if !ignores_sites
                && let Some(damage) = crate::catalog::druid::site_entry_damage(state, site, unit_id, None, at)
            {
                push(site.controller, Some(damage), Acting::Site);
                needs_site_settlement = true;
                site_trigger = true;
            }
            let visit = crate::movement::SiteVisit::entry(unit_id, at, grouped & crate::grid::bit(at.sq) == 0);
            let reaction = visit.reaction(state, site, unit, registry);
            let site_acts = reaction != PrintedSiteMovement::None;
            needs_site_settlement |= reaction == PrintedSiteMovement::Damage;
            // A single, ordinary entrant receives its Dark Alley mark in
            // Arrival::finish. Keep every site in multi-entrant and oversized
            // windows, regardless of which corner stores the unit's anchor.
            let hides = matches!(site.card.site_modifier(), Some(crate::sites::rules::SiteModifier::FirstEntryStealth));
            watched |= watcher.is_some();
            site_trigger |= site_acts && (!hides || units.len() > 1 || unit.footprint.is_some());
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
    // Simultaneous Genesis abilities use the same declaration window even
    // when no site reacts. The first can change the second's legal choices.
    let ordered = entry_keyword || granted_genesis || genesis_count > 1 || watched || before_marks
        || (site_trigger && (count > 1 || needs_site_settlement));
    (ordered.then_some(orders), grouped)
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

/// Equal occurrences each resolve, but choosing among identical copies
/// cannot change the order. Only publish distinct choices to the player.
pub(crate) fn order_choices(
    state: &GameState, orders: &mut Orders,
) -> Option<(PlayerId, smallvec::SmallVec<[Action; 4]>)> {
    for player in crate::turn::order::storyline_order(state.active_player) {
        let order = &mut orders[usize::from(player)];
        // A nested hunt can kill a hunter. A displaced animated artifact
        // can stop being a unit before its rider's arrival is ordered.
        // Neither can fight, even though both triggered on entry.
        order.retain_pending(|event| !matches!(event, Trigger::Hunt(hunt) if !hunt.can_meet(state)));
        if order.complete_if_forced() { continue; }
        let mut offers = smallvec::SmallVec::new();
        let purpose = pursuit_purpose(order);
        for trigger in order.remaining() {
            let action = trigger.action(purpose);
            if !offers.contains(&action) { offers.push(action); }
        }
        if offers.len() > 1 { return Some((player, offers)); }
        order.declare_remaining();
    }
    None
}

#[cfg(test)]
mod tests {
    use crate::cards::card_by_name;
    use crate::effects::{NoopRegistry, summon_token_at};
    use crate::engine::{Action, DeckSpec, HandChoice, apply_action_without_hooks, create_game_with_first};
    use crate::grid::Region;
    use crate::state::{GameState, Phase, Site};
    use crate::summon::EntryBatch;

    #[derive(Clone, Copy, Debug)]
    enum Path { Summon, Teleport, Displace }

    fn spent_sites(state: &GameState) -> u32 {
        state.sites.iter().flatten().filter(|s| s.triggered_this_turn)
            .fold(0, |mask, site| mask | crate::grid::bit(site.sq))
    }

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
        let cases = include_str!("../../verification/fixtures/arrivals.txt");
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
            let mut destinations = [None; 8];
            let mut selected = crate::slots::Slots::default();
            let ids = [x, y, z].map(|code| {
                let sq = if code < 4 { 2 } else { 3 };
                let from = if code < 2 { sq } else { sq + 5 };
                let id = summon_token_at(&mut state, "Foot Soldier", code % 2, from, Region::Surface).unwrap();
                if code >= 2 {
                    let slot = state.unit_index(id).unwrap();
                    destinations[slot] = Some(Loc { sq, region: Region::Surface });
                    selected.insert(slot);
                    batch.push(id);
                }
                id
            });
            let rows = state.units.len();
            let moves = crate::ecs::relocate::plan_unit_displacements(&mut state, &destinations[..rows], &selected)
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
                        crate::movement::pursuit::resume::<false, _>(&mut branch, &NoopRegistry, &mut trace);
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
                        assert_eq!(spent_sites(&branch), spent, "{path:?} {line}");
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
        let mut dest = [None; 8];
        dest[slot] = Some(at(2));
        let other_slot = pair.unit_index(other).unwrap();
        dest[other_slot] = Some(at(3));
        let moves = crate::ecs::relocate::plan_unit_displacements(&mut pair, &dest, &[slot, other_slot].into_iter().collect()).unwrap().commit();
        crate::catalog::cage::Arrivals::new(moves).resume::<false, _>(&mut pair, &NoopRegistry, &mut Vec::new());
        // Collect all entering portions before resolving the step's triggers.
        crate::movement::pursuit::resume::<false, _>(&mut pair, &NoopRegistry, &mut Vec::new());
        assert!(!pair.has_pending_response(), "two enemy units entered square 3");
        assert_eq!(spent_sites(&pair), 0);

        state.relocate_unit(slot, 2, Region::Surface, true);
        let mut hooks = RelocationHooks::for_step(&mut state, wide, at(7), at(2), true).unwrap();
        hooks.advance::<false, _>(&mut state, &NoopRegistry, &mut Vec::new());
        crate::movement::pursuit::resume::<false, _>(&mut state, &NoopRegistry, &mut Vec::new());
        assert_eq!(spent_sites(&state), 1 << 3);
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
        assert_eq!(spent_sites(&state), 1 << 3);
    }
}
