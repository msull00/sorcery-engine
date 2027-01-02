//! Ongoing effects. Resolve conditional abilities against their prerequisite
//! layer, never against the previous pass's final controller or disabled flag.
//! See the Codex, Ordering Ongoing Effects (spec/codex.tsv).
use crate::cards::{CardId, Elements, Keywords, Rarity, Thresholds};
use crate::ecs::geometry;
use crate::grid::{GRID_H, GRID_W, Loc, Region, TerrainMasks, adjacent_mask, bit, nearby_mask};
use crate::sites::rules::WaterAuras;
use crate::slots::Slots;
use crate::state::{Artifact, Aura, GameState, Mutation, PlayerId, Site, Unit};
use smallvec::SmallVec;

use crate::ongoing::{Grant, Selector};
use crate::generated_cards::minion_grants;
use crate::abilities_layer::{active_cards, has_active_rule, has_rule, passives};

fn active_grants(state: &GameState, source: &Unit) -> impl Iterator<Item = (Selector, i16)> {
    active_cards(state, source).into_iter().flat_map(minion_grants).filter_map(|&grant| match grant {
        Grant::Power(selector, amount) => Some((selector, amount)),
        _ => None,
    })
}

// Control candidates are collected before silence and disables settle.
// A silenced unit may still be borrowing a particular grant from an item.
fn active_control(state: &GameState, source: &Unit, selector: Selector, limit: Option<i16>) -> bool {
    has_active_rule(state, source, |card| minion_grants(card).contains(&Grant::Control(selector, limit)))
}

/// Terrain and disable queries can affect which artifacts work. Snapshot the
/// abilities those queries need before allowing them to read one another.
#[derive(Clone, Copy, Default)]
struct EarlyGrants {
    flood: bool,
    suppress_affinity: bool,
    disable_immunity: bool,
}

impl EarlyGrants {
    fn from_cards(cards: &[CardId]) -> Self {
        Self {
            flood: cards.iter().copied().any(crate::catalog::minion_modifiers::floods_occupied_sites),
            suppress_affinity: cards.iter().copied().any(crate::catalog::minion_combat::suppresses_affinity),
            disable_immunity: cards.iter().copied().any(crate::catalog::minion_genesis::grants_disable_immunity),
        }
    }

    fn apply(self, unit: &mut Unit) {
        unit.granted_flood = self.flood;
        unit.granted_suppresses_affinity = self.suppress_affinity;
        unit.granted_disable_immunity = self.disable_immunity;
    }
}

/// One immutable board pass. The borrow ends before a preview can change the world.
pub struct BoardEvaluation<'a> {
    state: &'a GameState,
    terrain: TerrainMasks,
    owned: [u32; 2],
    digging: [u32; 2],
    hellmouth: u32,
    grants: SmallVec<[(&'a Unit, Selector, i16); 4]>,
    water_grants: SmallVec<[(&'a Unit, u32, i16); 2]>,
}

impl<'a> BoardEvaluation<'a> {
    pub fn new(state: &'a GameState) -> Self {
        let mut owned = [0; 2];
        let mut digging = [0; 2];
        let mut hellmouth = 0;
        let mut grants = SmallVec::new();
        let mut water_grants = SmallVec::new();
        let terrain = state.terrain_masks();
        for (sq, site) in state.sites.iter().enumerate() {
            let Some(site) = site else { continue };
            if !site.is_rubble {
                owned[usize::from(site.controller)] |= bit(sq as u8);
            }
            hellmouth |= crate::catalog::site_modifiers::hellmouth_area(state, site);
        }
        for unit in &state.units {
            digging[usize::from(unit.before_conditional_control())] |= crate::casting::minion::digging_area(state, unit);
            if let Some(delta) = crate::catalog::minion_combat::water_bonus_source(state, unit) {
                let body = geometry::occupied_water_bodies(state, unit, terrain);
                water_grants.push((unit, body, delta));
            }
            for (selector, amount) in active_grants(state, unit) {
                grants.push((unit, selector, amount));
            }
        }
        Self { state, terrain, owned, digging, hellmouth, grants, water_grants }
    }

    fn water_bonus(&self, unit: &Unit) -> i16 {
        if self.water_grants.is_empty() {
            return 0;
        }
        let squares = geometry::occupied_sites(self.state, unit);
        self.water_grants.iter().filter_map(|&(source, body, delta)| {
            // A unit taken by Pied Piper of Hameln changes sides after power is counted.
            (source.before_conditional_control() == unit.before_conditional_control()
                && source.id != unit.id && body & squares != 0)
                .then_some(delta)
        }).sum()
    }

    pub fn terrain(&self) -> TerrainMasks { self.terrain }

    pub fn site_owner_mask(&self, player: PlayerId) -> u32 { self.owned[usize::from(player)] }

    pub fn unit_keywords(&self, unit: &Unit) -> Keywords {
        self.state.keywords_with(unit, Some(self))
    }

    pub fn effective_stats(&self, unit: &Unit) -> (i16, i16) {
        self.state.stats_with(unit, Some(self))
    }
}



pub(crate) use crate::generated_cards::layer_ops::*;

pub(crate) enum NamedPower {
    Nearby { name: CardId, shares_name: bool },
    Cemetery(CardId),
}

pub(crate) enum PowerRank {
    Strongest,
    Weakest,
}



#[derive(Clone, Copy)]
enum SilenceSource {
    Bower(u8),
    Sisters(usize),
    Aura(usize),
}

fn silences_artifacts(aura: &Aura) -> bool {
    use crate::generated_rule_permissions::AreaSilence;
    matches!(aura.card.area_silence(), Some(AreaSilence::Affected { artifacts: true, .. }))
}

/// Whether the unit occupies a site that an aura affects.
fn on_affected_site(state: &GameState, aura: &Aura, unit: &Unit) -> bool {
    geometry::locations(state, unit)
        .any(|at| at.region != Region::Void && aura.sq_mask & bit(at.sq) != 0 && state.sites[usize::from(at.sq)].is_some())
}

fn ward_benefits(state: &GameState, unit: &Unit) -> impl Iterator<Item = WardBenefit> {
    active_cards(state, unit).into_iter().filter_map(crate::generated_cards::ward_benefit)
}

fn forward_row(sq: u8, player: PlayerId) -> usize {
    let row = usize::from(sq) / GRID_W;
    if player == 0 { row } else { GRID_H - 1 - row }
}

fn foremost_row(unit: &Unit, player: PlayerId) -> usize {
    geometry::squares(geometry::occupied_squares(unit))
        .map(|sq| forward_row(sq, player))
        .max()
        .expect("unit occupies at least one square")
}

// Compute the unit's intrinsic and borrowed keywords before disability
// suppresses them. A terrain restriction can itself cause the disability.
fn bound_keywords(state: &GameState, unit: &Unit) -> Keywords {
    let mut keywords = unit.extra_keywords.union(unit.temp_keywords);
    keywords.0 |= crate::abilities_layer::granted_keywords(state, unit);
    if unit.airborne_until_start.is_some() || unit.resolving_flights.is_some() {
        keywords.0 |= Keywords::AIRBORNE;
    }
    if !unit.silenced {
        keywords = keywords.union(unit.printed_keywords());
    }
    keywords
}

fn bound_disabled(state: &GameState, unit: &Unit, terrain: TerrainMasks) -> bool {
    let keywords = bound_keywords(state, unit);
    let occupied = geometry::occupied_squares(unit);
    (keywords.has(Keywords::WATERBOUND) && terrain.water & occupied == 0)
        || (keywords.has(Keywords::LANDBOUND) && terrain.land & occupied == 0)
}

impl Unit {
    pub(crate) fn passive_order(&self) -> u16 {
        self.passive_timestamp.map_or(self.id, std::num::NonZeroU16::get)
    }
}

pub(crate) fn minion_types_are_evil(types: u32) -> bool {
    use crate::generated_cards::{DEMON_MINION_TYPE, MONSTER_MINION_TYPE, UNDEAD_MINION_TYPE};
    types & (DEMON_MINION_TYPE | MONSTER_MINION_TYPE | UNDEAD_MINION_TYPE) != 0
}

impl GameState {
    pub(crate) fn saint_redeems_minions(&self) -> bool {
        self.units.iter().any(|unit| {
            crate::abilities_layer::has_rule(self, unit, CardId::removes_evil) && !unit.silenced && !unit.is_disabled()
        })
    }

    fn corrupt_types(&self, player: PlayerId, types: u32) -> u32 {
        use crate::generated_cards::*;
        if types & (BEAST_MINION_TYPE | MORTAL_MINION_TYPE | ANGEL_MINION_TYPE) == 0
            || !self.avatar_of(player).is_some_and(|u| {
                crate::abilities_layer::has_rule(self, u, CardId::converts_allied_types) && !u.silenced && !u.is_disabled()
            })
        {
            return types;
        }
        let mut result = types;
        for (base, added) in [
            (BEAST_MINION_TYPE, MONSTER_MINION_TYPE),
            (MORTAL_MINION_TYPE, UNDEAD_MINION_TYPE),
            (ANGEL_MINION_TYPE, DEMON_MINION_TYPE),
        ] {
            if types & base != 0 {
                result |= added;
            }
        }
        result
    }

    // Type precedes control. A King acquiring a minion cannot change the
    // subtypes against which that same grant was evaluated.
    pub(crate) fn effective_minion_types(&self, unit: &Unit) -> u32 {
        let types = unit.minion_types();
        let controller = unit.base_controller();
        let mut result = self.corrupt_types(controller, types);
        if !unit.is_avatar
            && crate::catalog::site_modifiers::bower_of_bliss_active(self)
            && !self.unit_ignores_site_abilities(unit)
        {
            let mortal = crate::generated_cards::MORTAL_MINION_TYPE;
            let beast = crate::generated_cards::BEAST_MINION_TYPE;
            if result & mortal != 0 {
                result = (result & !mortal) | beast;
            }
        }
        let faerie = crate::generated_cards::FAERIE_MINION_TYPE;
        if !unit.is_avatar && result & faerie == 0
            && self.active_bearer_artifacts(unit).any(|artifact| crate::generated_cards::bearer_gains_faerie(artifact.card))
            && !self.unit_protected_from_non_unit(unit)
        {
            result |= faerie;
        }
        if crate::catalog::minion_triggers::hyena_demon(self, unit) {
            result |= crate::generated_cards::DEMON_MINION_TYPE;
        }
        result |= crate::catalog::borrowed_abilities::bust_types(self, unit);
        if result != types && self.unit_cannot_be_modified(unit) {
            types
        } else {
            result
        }
    }

    /// The types of a card outside the realm. Corruptor adds types to its player's cards everywhere (FAQ).
    pub(crate) fn types_off_realm(&self, owner: PlayerId, card: CardId) -> u32 {
        self.corrupt_types(owner, crate::generated_cards::MINION_TYPES[card.0 as usize])
    }

    pub(crate) fn evil_in_hand(&self, player: PlayerId, card: CardId) -> bool {
        minion_types_are_evil(self.types_off_realm(player, card)) && !self.saint_redeems_minions()
    }

    pub(crate) fn belongs_to(&self, unit: &Unit, tribe: u32) -> bool {
        !unit.is_avatar && self.effective_minion_types(unit) & tribe != 0
    }

    fn strips_ward(source: &Unit) -> bool {
        !source.silenced && !source.is_disabled()
            && matches!(crate::generated_cards::mark_loss_rule(source.card), Some(MarkLoss::NearbyWard))
    }

    fn strips_stealth(&self, source: &Unit, target: &Unit) -> bool {
        source.controller != target.controller
            && !source.silenced
            && !source.is_disabled()
            && match crate::generated_cards::mark_loss_rule(source.card) {
                Some(MarkLoss::NearbyEnemyStealth) => geometry::in_proximity(self, source, target, true),
                Some(MarkLoss::RealmEnemyStealth) => true,
                _ => false,
            }
    }

    /// Whether a unit would lose its Stealth or Ward for good at any of these places.
    pub(crate) fn loses_mark_at(&self, unit: &Unit, mut places: impl Iterator<Item = Loc>) -> bool {
        if !unit.stealth && !unit.ward {
            return false;
        }
        let watched = if unit.stealth { self.watched_squares()[usize::from(unit.controller)] } else { 0 };
        let sources: SmallVec<[&Unit; 4]> = self.units.iter().filter(|source| source.id != unit.id
            && crate::generated_cards::mark_loss_rule(source.card).is_some()).collect();
        (watched != 0 || !sources.is_empty()) && places.any(|at| {
            let there = geometry::at_anchor(unit, at);
            (at.region == Region::Surface && watched & geometry::occupied_squares(&there) != 0)
                || sources.iter().any(|source| (unit.stealth && self.strips_stealth(source, &there))
                    || (unit.ward && Self::strips_ward(source) && geometry::in_proximity(self, source, &there, true)))
        })
    }

    fn refresh_enemy_stealth(&mut self) {
        if !self.units.iter().any(|unit| unit.stealth) {
            return;
        }
        for index in 0..self.units.len() {
            let target = &self.units[index];
            if target.stealth
                && self.units.iter().any(|source| self.strips_stealth(source, target))
            {
                self.units[index].stealth = false;
            }
        }
        self.refresh_watchtowers();
    }

    /// For each player, the squares where their units atop a site lose Stealth to an enemy Watchtower.
    fn watched_squares(&self) -> [u32; 2] {
        use crate::generated_cards::mark_loss_rule;
        let mut covered = [0u32; 2];
        let mut silenced = None;
        let wrap = self.edges_connected();
        for site in self.sites.iter().flatten() {
            if matches!(
                mark_loss_rule(site.card),
                Some(MarkLoss::EnemyStealthAtopNearbySites)
            ) && !site.is_rubble
                && *silenced.get_or_insert_with(|| self.site_silence_mask()) & bit(site.sq) == 0
            {
                covered[1 - usize::from(site.controller)] |= nearby_mask(site.sq, wrap);
            }
        }
        covered
    }

    fn refresh_watchtowers(&mut self) {
        if !self.units.iter().any(|unit| unit.stealth) {
            return;
        }
        let covered = self.watched_squares();
        if covered == [0, 0] {
            return;
        }
        for index in 0..self.units.len() {
            let unit = &self.units[index];
            if unit.stealth
                && geometry::locations(self, unit).any(|at| {
                    at.region == Region::Surface
                        && covered[usize::from(unit.controller)] & bit(at.sq) != 0
                        && self.sites[usize::from(at.sq)].is_some()
                })
            {
                self.units[index].stealth = false;
            }
        }
    }

    fn refresh_ward_loss(&mut self) {
        if !self.units.iter().any(|unit| unit.ward)
            && !self.sites.iter().flatten().any(|site| site.ward)
        {
            return;
        }
        let mut sources = SmallVec::<[usize; 4]>::new();
        for index in 0..self.units.len() {
            let unit = &self.units[index];
            if Self::strips_ward(unit) {
                sources.push(index);
            }
            if unit.ward && !self.can_bear_ward(unit) {
                self.units[index].ward = false;
            }
        }
        // Codex, Ward: a disabled site loses its mark even without a nearby Ward remover.
        let disabled = crate::courts::disabled_sites(self);
        if sources.is_empty() && disabled == 0 {
            return;
        }
        let wrap = self.edges_connected();
        let covered_sites = sources
            .iter()
            .flat_map(|&index| geometry::squares(geometry::occupied_squares(&self.units[index])))
            .fold(disabled, |covered, square| covered | nearby_mask(square, wrap));
        for site in self.sites.iter_mut().flatten() {
            if covered_sites & bit(site.sq) != 0 {
                site.ward = false;
            }
        }
        for index in 0..self.units.len() {
            let target = &self.units[index];
            if target.ward
                && sources.iter().any(|&source| {
                    geometry::in_proximity(self, &self.units[source], target, true)
                })
            {
                self.units[index].ward = false;
            }
        }
    }

    /// Assign entry timestamps in active-player order. Callers supply each
    /// player's cards in their chosen order. Leave resolution order untouched.
    pub(crate) fn simultaneous_passives(&mut self, ids: &[u16]) {
        if ids.len() < 2 {
            return;
        }
        let mut timestamps: smallvec::SmallVec<[u16; 4]> = ids.iter().copied().collect();
        timestamps.sort_unstable();
        let mut order = timestamps.into_iter();
        for player in [self.active_player, 1 - self.active_player] {
            for &id in ids {
                if let Some(index) = self.unit_index(id) {
                    let unit = &mut self.units[index];
                    let original = unit.base_controller();
                    if original == player {
                        unit.passive_timestamp = order.next().and_then(std::num::NonZeroU16::new);
                    }
                }
            }
        }
        self.refresh_ongoing_effects();
        crate::summon::settle_marks(self, ids);
    }

    pub(crate) fn artifact_carrying_bans(&self) -> [u32; 4] {
        let mut banned = [0; 4];
        for source in self.artifact_sources() {
            if source.card.def().keywords.has(Keywords::BLOCKS_CARRYING_HERE)
                && !self.artifact_silenced_by_acid_rain(&source)
            {
                banned[source.region as usize] |= bit(source.sq);
            }
        }
        banned
    }

    /// Resolve derived properties from the underlying rows every time. Never
    /// feed the previous pass's controller or passive silence into a new pass.
    pub(crate) fn refresh_ongoing_effects(&mut self) {
        self.realm.owner_control = false;
        if self.special_actions.is_allocated() {
            crate::catalog::special_actions::prune_voidwalk(self);
        }
        if self.identity_control.is_allocated() {
            crate::catalog::identity_control::release_puppets(self);
        }
        crate::ecs::forms::sync_auras(self);
        let banned = self.artifact_carrying_bans();
        if banned != [0; 4] {
            // The artifact stops being carried even when it cannot be dropped.
            for item in &mut self.artifacts {
                if banned[item.region as usize] & bit(item.sq) != 0 {
                    item.carried_by = None;
                }
            }
        }
        crate::catalog::cage::refresh_disables(self);
        // Slots are stable only during this refresh. Collect printed sources
        // here, then read silence, disables and control at their own layer.
        let mut control = SmallVec::<[(usize, Selector); 4]>::new();
        let mut conditional_control = SmallVec::<[(u16, usize, Selector, i16); 2]>::new();
        let mut bound = SmallVec::<[usize; 2]>::new();
        let mut removal = false;
        for site in self.sites.iter_mut().flatten() {
            site.end_loan();
            site.ordered_bower = None;
        }
        for unit in &mut self.realm.units {
            unit.reset_control();
            unit.ordered_rain = None;
            EarlyGrants::default().apply(unit);
            unit.granted_angel = false;
            if std::mem::take(&mut unit.ongoing_silence) {
                unit.silenced = unit.temp_silence;
            }
            unit.suppress_disables = self.immediate_magic.empowerment[usize::from(unit.controller)] > 0;
        }
        let mut early = SmallVec::<[(usize, EarlyGrants); 2]>::new();
        let mut angels = SmallVec::<[usize; 2]>::new();
        // A grant can read another unit. Clear the previous layer for every
        // unit before collecting either printed or borrowed sources.
        for (index, unit) in self.units.iter().enumerate() {
            // Control that reads power waits for power modifiers. Other control
            // resolves before allied selectors, including a grant on the same source.
            let abilities = passives(self, unit);
            if crate::catalog::borrowed_abilities::bust_types(self, unit) & crate::generated_cards::ANGEL_MINION_TYPE != 0 {
                angels.push(index);
            }
            if abilities.len() > 1 {
                early.push((index, EarlyGrants::from_cards(&abilities[1..])));
            }
            for &grant in abilities.iter().copied().flat_map(minion_grants) {
                match grant {
                    Grant::Control(selector, Some(limit)) =>
                        conditional_control.push((unit.passive_order(), index, selector, limit)),
                    Grant::Control(selector, None) => control.push((index, selector)),
                    Grant::Power(..) => {}
                }
            }
            if abilities.iter().any(|card| card.requires_adjacent_spellcaster()) {
                bound.push(index);
            }
            removal |= abilities.iter().any(|card| card.silences_by_timestamp());
        }
        for slot in angels {
            self.realm.units[slot].granted_angel = true;
        }
        for (slot, grants) in early.drain(..) {
            grants.apply(&mut self.realm.units[slot]);
        }
        if removal
            || self.auras.iter().any(|aura| aura.card.silences_area() || silences_artifacts(aura))
            || self
                .artifacts
                .iter()
                .any(|a| a.card.silences_bearer())
            || self.site_modifiers.area_mask(crate::sites::rules::NearbySiteEffect::SilenceMinionsAtop) != 0
            || crate::catalog::site_modifiers::bower_of_bliss_active(self)
        {
            self.refresh_silence();
            // An active Bust can grant the same text the bearer just lost.
            for (slot, unit) in self.units.iter().enumerate() {
                if unit.silenced {
                    let cards = crate::abilities_layer::granted(self, unit);
                    early.push((slot, EarlyGrants::from_cards(&cards)));
                }
            }
            for (slot, grants) in early {
                grants.apply(&mut self.realm.units[slot]);
            }
        }
        self.refresh_disables(&[]);
        self.refresh_control(&control, false);
        // Conditional disables depend on grants from the new controller.
        if !bound.is_empty() {
            self.refresh_disables(&bound);
        }
        conditional_control.retain(|&mut (_, slot, selector, limit)| {
            active_control(self, &self.units[slot], selector, Some(limit))
        });
        conditional_control.sort_by_key(|&(order, slot, ..)| (order, slot));
        for (_, slot, selector, limit) in conditional_control {
            self.apply_power_control(slot, selector, limit);
        }
        // A King's grant depends on who controls him. If Pied Piper took him,
        // his subjects follow him to his new side.
        if control.iter().any(|&(slot, _)| self.units[slot].conditionally_controlled()) {
            self.refresh_control(&control, true);
        }
        self.refresh_deeds();
        crate::catalog::minion_conditions::apply_king_arthur_control(self);
        // Control can change after the first pass. Keep every disable cause
        // intact so sleep, timed and continuous effects expire independently.
        if self.immediate_magic.empowerment != [0, 0] {
            for unit in &mut self.realm.units {
                unit.suppress_disables = self.immediate_magic.empowerment[usize::from(unit.before_conditional_control())] > 0;
                if unit.suppress_disables {
                    unit.silenced = false;
                }
            }
        }
        self.hold_disables();
        for unit in &mut self.realm.units {
            if (unit.ward || unit.stealth) && !unit.is_avatar && unit.is_disabled() {
                // Codex, Disabled: a disabled minion loses Stealth and Ward marks.
                unit.ward = false;
                unit.stealth = false;
            }
        }
        self.refresh_ward_loss();
        self.refresh_enemy_stealth();
        if self.immediate_magic.is_allocated() && !self.immediate_magic.control_while_stealthed.is_empty() {
            let mut infiltrators = std::mem::take(&mut self.immediate_magic.control_while_stealthed);
            let before = infiltrators.len();
            infiltrators.retain(|&(id, ..)| self.unit_index(id).is_some_and(|slot| self.units[slot].stealth));
            let revealed = infiltrators.len() != before;
            self.immediate_magic.control_while_stealthed = infiltrators;
            if revealed {
                // Losing Stealth ended a control effect. Settle again without it.
                return self.refresh_ongoing_effects();
            }
        }
    }

    // Only add a site to the ordinary timestamp pass for an isolated
    // three-way loop. Leave all other positions on the normal site path.
    fn isolated_bower(&mut self, sources: &[(u16, SilenceSource)]) -> Option<(u16, u8, usize)> {
        use crate::generated_rule_permissions::TerrainRule;
        let [(_, SilenceSource::Sisters(index)), (time, SilenceSource::Aura(i))] = sources else {
            return None;
        };
        let aura = self.auras[*i];
        if *time == 0 || self.auras.len() != 1 || !silences_artifacts(&aura)
            || self.site_modifiers.area_mask(crate::sites::rules::NearbySiteEffect::SilenceMinionsAtop) != 0
            || self.units.iter().filter(|u| !u.is_avatar).count() != 2
        {
            return None;
        }
        let form = self.unit_index(aura.id)?;
        let sisters = &self.units[*index];
        if !sisters.card.silences_by_timestamp()
            || sisters.minion_types() & crate::generated_cards::MORTAL_MINION_TYPE == 0
            || self.unit_ignores_site_abilities(sisters)
            || self.artifacts.iter().any(|a| {
                !self.players.iter().any(|player| a.carried_by == Some(player.avatar_unit_id))
            })
        {
            return None;
        }
        let mut bowers = self.sites.iter().flatten().filter(|site| {
            site.card.terrain_rule() == Some(TerrainRule::SilenceMortalsAsBeasts)
        });
        let site = *bowers.next()?;
        if bowers.next().is_some() || aura.sq_mask & bit(site.sq) == 0
            || self.sites.iter().flatten().any(|s| aura.sq_mask & bit(s.sq) != 0
                && crate::sites::rules::site_is_fixed(self, s))
        {
            return None;
        }
        // Check for independent blockers with Rain temporarily out of the
        // mask. Restore the ordinary calculation even if a check fails.
        self.units[form].ordered_rain = Some(false);
        let clear = crate::catalog::sites_auras::site_active(self, &site)
            && [*index, form].into_iter().all(|slot| {
                let u = &self.units[slot];
                !u.silenced && !u.is_disabled() && !u.suppress_disables
                    && !crate::abilities_layer::may_borrow(self, u)
                    && !self.unit_cannot_be_modified(u) && !self.disabled_from_outside(u)
                    && !self.root_spider_disables(u, None)
            });
        self.units[form].ordered_rain = None;
        clear.then_some((site.bower_after.unwrap_or(0), site.sq, form))
    }

    fn refresh_silence(&mut self) {
        let mut sources = smallvec::SmallVec::<[(u16, SilenceSource); 4]>::new();
        for index in 0..self.units.len() {
            let u = &self.units[index];
            let locked = self.bears_active(u, crate::cards::CardId::locks_bearer_modifiers);
            if (locked || crate::catalog::equipment_rules::unit_silenced_by_artifact(self, u))
                && !self.resists_modification(u)
                && !u.suppress_disables
            {
                let unit = &mut self.units[index];
                // An Avatar can't be silenced by an effect that doesn't name Avatars.
                if !unit.is_avatar {
                    unit.ongoing_silence = !unit.silenced;
                    unit.silenced = true;
                }
                // Existing marks survive silence. A bearer that can't be modified can't have them.
                if locked {
                    unit.ward = false;
                    unit.stealth = false;
                }
            } else if has_rule(self, u, CardId::silences_by_timestamp) && !u.independently_disabled() {
                sources.push((u.passive_order(), SilenceSource::Sisters(index)));
            }
        }
        // A removal precedes the ability it removes unless they compete
        // (Codex: Ordering Ongoing Effects).
        // So an Aura that no silencer reaches comes before them all.
        let reached = |aura: &Aura| aura.animation.is_some()
            && self.unit_index(aura.id).is_some_and(|form| sources.iter().any(|(_, source)| {
                matches!(source, SilenceSource::Sisters(index)
                    if geometry::in_proximity(self, &self.units[*index], &self.units[form], true))
            }) || self.auras.iter().any(|other| {
                other.id != aura.id && other.card.silences_area() && on_affected_site(self, other, &self.units[form])
            }));
        let auras: SmallVec<[_; 2]> = self.auras.iter().enumerate()
            .filter(|(_, aura)| aura.card.silences_area() || silences_artifacts(aura))
            .map(|(index, aura)| (if reached(aura) { aura.id } else { 0 }, SilenceSource::Aura(index)))
            .collect();
        sources.extend(auras);
        if let Some((after, sq, form)) = self.isolated_bower(&sources) {
            self.units[form].ordered_rain = Some(false);
            self.sites[sq as usize].as_mut().unwrap().ordered_bower = Some(false);
            sources.push((after, SilenceSource::Bower(sq)));
        }
        // A Bower dates from just after the last entity already in play.
        sources.sort_by_key(|&(timestamp, source)| (timestamp, matches!(source, SilenceSource::Bower(_))));
        // Silent Hills and Bowers outside a cycle still apply up front.
        self.silence_units(crate::catalog::site_modifiers::unit_silenced_by_site);
        for (_, source) in sources {
            match source {
                SilenceSource::Bower(sq) => {
                    let site = self.sites[sq as usize].as_ref().unwrap();
                    if crate::catalog::sites_auras::site_active(self, site) {
                        self.sites[sq as usize].as_mut().unwrap().ordered_bower = Some(true);
                        self.silence_units(crate::catalog::site_modifiers::unit_silenced_by_site);
                    }
                }
                SilenceSource::Sisters(index) => {
                    let source = self.units[index];
                    if !source.silenced
                        && !self.root_spider_disables(&source, None)
                        && !self.disabled_before(&source)
                    {
                        self.silence_units(|state, target| {
                            source.id != target.id && geometry::in_proximity(state, &source, target, true)
                        });
                    }
                }
                SilenceSource::Aura(index) => {
                    let aura = self.auras[index];
                    if aura.animation.is_some()
                        && let Some(index) = self.unit_index(aura.id)
                        && {
                            let unit = &self.units[index];
                            unit.silenced
                                || unit.independently_disabled()
                                || self.root_spider_disables(unit, Some(aura.id))
                                || self.disabled_before(unit)
                        }
                    {
                        continue;
                    }
                    // Acid Rain names artifacts, and an Automaton is one.
                    if silences_artifacts(&aura) {
                        if let Some(form) = self.unit_index(aura.id)
                            && let Some(applied) = &mut self.units[form].ordered_rain
                        {
                            *applied = true;
                        }
                        self.silence_units(|state, target| {
                            target.card.def().card_type == crate::cards::CardType::Artifact
                                && geometry::locations(state, target).any(|at| Self::artifact_silence_reaches(aura.sq_mask, at))
                        });
                        continue;
                    }
                    // The aura checks whether it can apply before including its
                    // own animated form in the same set of affected minions.
                    self.silence_units(|state, target| on_affected_site(state, &aura, target));
                }
            }
        }
    }

    /// Whether something already disables this silencer when its own effect
    /// would apply: anything no silencer can stop, or an older minion that
    /// disables minions at rest. Reads the board, never the previous pass.
    fn disabled_before(&self, silencer: &Unit) -> bool {
        if silencer.suppress_disables {
            return false;
        }
        let outside = Slots::of(&self.units, |unit| {
            self.disabled_from_outside(unit) || self.root_spider_disables(unit, None)
        });
        let resting = crate::resting::disabled_slots(self, &outside, Some(silencer.passive_order()));
        self.unit_index(silencer.id).is_some_and(|slot| outside.contains(slot) || resting.contains(slot))
    }

    /// Disables that don't come from a rest watcher, a Root Spider or the
    /// unit's own keywords.
    fn disabled_from_outside(&self, unit: &Unit) -> bool {
        !unit.is_avatar
            && (crate::catalog::sites_auras::aura_disables_unit(self, unit)
                || ((unit.held_disabled || crate::catalog::site_modifiers::unit_disabled_by_site(self, unit))
                    && !self.unit_ignores_site_abilities(unit))
                || crate::catalog::artifacts_avatars::artifact_disables_unit(self, unit)
                || crate::catalog::equipment_rules::artifact_disables_unit(self, unit)
                || crate::catalog::minion_conditions::hollow_one_disabled(self, unit)
                || crate::catalog::minion_genesis::minion_disables_unit(self, unit)
                || crate::catalog::minion_turn_choices::minion_disables_unit(self, unit)
                || crate::catalog::special_actions::carried_enemy_disabled(self, unit)
                || crate::catalog::minion_flights::carried_disabled(self, unit))
            && !self.unit_cannot_be_modified(unit)
            && !crate::catalog::artifacts_avatars::cannot_be_disabled(unit)
    }

    /// "Disable effects on minions here are permanent, but are removed if they leave" (Permafrost).
    /// They skip their usual end.
    pub(crate) fn holds_disable(&self, unit: &Unit) -> bool {
        self.held_by(crate::catalog::site_triggers::permafrost_mask(self), unit)
    }

    /// Whatever disabled a minion at Permafrost, it stays disabled there. No cause needs to know how it is held.
    fn hold_disables(&mut self) {
        let permafrost = crate::catalog::site_triggers::permafrost_mask(self);
        if permafrost == 0 { return; }
        for slot in 0..self.units.len() {
            let unit = &self.units[slot];
            if !unit.held_disabled && unit.is_disabled() && self.held_by(permafrost, unit) {
                self.units[slot].held_disabled = true;
            }
        }
    }

    fn held_by(&self, permafrost: u32, unit: &Unit) -> bool {
        permafrost != 0 && !unit.is_avatar
            && geometry::occupied_sites(self, unit) & permafrost != 0
            && !self.unit_ignores_site_abilities(unit)
    }

    fn disables_above(&self, unit: &Unit) -> bool {
        unit.region == Region::Underground
            && !unit.independently_disabled()
            && crate::abilities_layer::unsilenced_rule(self, unit, |card| {
                card.disables_above_when_burrowed().then_some(())
            }).is_some()
    }

    fn root_spider_disables(&self, source: &Unit, before: Option<u16>) -> bool {
        self.units.iter().any(|spider| {
            self.disables_above(spider)
                && before.is_none_or(|order| spider.passive_order() < order)
                && geometry::locations(self, spider).any(|at| {
                    at.region == Region::Underground
                        && geometry::occupies(self, source, Loc { sq: at.sq, region: Region::Surface })
                })
        })
    }

    /// Silence all that the source reaches, together. That can bring others within its reach: edges
    /// may connect once Flat Realm Society is silenced.
    fn silence_units(&mut self, affects: impl Fn(&Self, &Unit) -> bool) {
        loop {
            let reached: SmallVec<[usize; 8]> = self.units.iter().enumerate().filter(|(_, target)| {
                !target.is_avatar
                    && !target.silenced
                    && !target.suppress_disables
                    && !self.unit_cannot_be_modified(target)
                    && affects(self, target)
            }).map(|(slot, _)| slot).collect();
            if reached.is_empty() {
                return;
            }
            for slot in reached {
                self.units[slot].ongoing_silence = true;
                self.units[slot].silenced = true;
            }
        }
    }

    fn set_control(&mut self, index: usize, controller: PlayerId) {
        let unit = &self.units[index];
        if unit.controller != controller && !self.unit_cannot_be_modified(unit) {
            self.units[index].apply_control(controller);
        }
    }

    /// Effects of spells and abilities that give one unit to a player, with
    /// the latest entity that was there before the effect.
    fn direct_control(&self) -> SmallVec<[(usize, PlayerId, u16); 4]> {
        let mut grants = SmallVec::new();
        for (index, unit) in self.units.iter().enumerate() {
            for (controller, after) in unit.mesmerism.into_iter().chain(unit.temp_control) {
                grants.push((index, controller, after));
            }
        }
        let infiltrators = self.immediate_magic.control_while_stealthed.iter().copied();
        let potions = self.equipment_rules.control_until_bearer_leaves.iter()
            .map(|&(id, _, controller, after)| (id, controller, after));
        for (id, controller, after) in infiltrators.chain(potions)
            .chain(crate::catalog::identity_control::puppet_control(self))
        {
            if let Some(index) = self.unit_index(id) {
                grants.push((index, controller, after));
            }
        }
        grants
    }

    /// Give each control change a place between entries, even if several
    /// take effect before another card enters the realm.
    pub(crate) fn control_timestamp(&mut self) -> u16 {
        if self.next_id == 0 { u16::MAX } else { self.alloc_id() }
    }

    /// `after_power` repeats the pass once Pied Piper has acted. It leaves the
    /// units he took alone, and power keeps the controllers it already used.
    fn refresh_control(&mut self, sources: &[(usize, Selector)], after_power: bool) {
        let held = Slots::of(&self.units, |unit| after_power && unit.conditionally_controlled());
        let give = |state: &mut Self, slot: usize, controller| {
            if held.contains(slot) || state.units[slot].controller == controller {
                return;
            }
            if !after_power {
                state.set_control(slot, controller);
            } else if !state.unit_cannot_be_modified(&state.units[slot]) {
                state.units[slot].apply_conditional_control(controller);
            }
        };
        // Sort grants by entry time. A direct grant on a control source is
        // independent of that source, so apply it before reading its controller.
        // Competing Kings depend on one another and retain timestamp order.
        enum Effect { Source(Selector), Direct(PlayerId), Possession(PlayerId) }
        let mut effects = SmallVec::<[(u32, u32, usize, Effect); 4]>::new();
        for (index, controller, after) in self.direct_control() {
            let time = u32::from(after) * 2 + 1;
            effects.push((time, time, index, Effect::Direct(controller)));
        }
        for (id, controller, after) in super::animation::possessions(self) {
            if let Some(index) = self.unit_index(id) {
                let time = u32::from(after) * 2 + 1;
                effects.push((time, time, index, Effect::Possession(controller)));
            }
        }
        for &(index, selector) in sources {
            let unit = &self.units[index];
            if !active_control(self, unit, selector, None) {
                continue;
            }
            let entry = u32::from(unit.passive_order()) * 2;
            for effect in &mut effects {
                if effect.2 == index && !matches!(effect.3, Effect::Source(_)) {
                    effect.0 = effect.0.min(entry.saturating_sub(1));
                }
            }
            effects.push((entry, entry, index, Effect::Source(selector)));
        }
        effects.sort_by_key(|&(order, time, index, _)| (order, time, index));
        for (_, _, index, effect) in effects {
            match effect {
                Effect::Source(selector) => {
                    let controller = self.units[index].controller;
                    for slot in 0..self.units.len() {
                        if selector.matches(self, &self.units[index], &self.units[slot]) {
                            give(self, slot, controller);
                        }
                    }
                }
                Effect::Direct(controller) => give(self, index, controller),
                // The same ability makes the artifact a minion, so it takes even one that
                // then bears itself and "can't be modified", such as Tabula Rasa.
                Effect::Possession(controller) => {
                    if !held.contains(index) && self.units[index].controller != controller {
                        self.units[index].apply_control(controller);
                    }
                }
            }
        }
    }

    fn apply_power_control(&mut self, source: usize, selector: Selector, limit: i16) {
        let controller = self.units[source].controller;
        for i in 0..self.units.len() {
            let unit = &self.units[i];
            if unit.controller == controller || !selector.matches(self, &self.units[source], unit) {
                continue;
            }
            if !self.unit_cannot_be_modified(unit) && self.unit_power(unit) <= limit {
                self.units[i].apply_conditional_control(controller);
            }
        }
    }

    fn refresh_deeds(&mut self) {
        // A Deed grants an ability to its bearer. The site follows the
        // bearer's effective controller, independently of physical ownership.
        let mut deeds = smallvec::SmallVec::<[(u16, u8, PlayerId); 2]>::new();
        for artifact in &self.artifacts {
            if !artifact.card.controls_bearer_site()
                || self.artifact_silenced_by_acid_rain(artifact)
            {
                continue;
            }
            let Some(slot) = artifact.carried_by.and_then(|id| self.unit_index(id)) else {
                continue;
            };
            let bearer = &self.units[slot];
            if !bearer.is_disabled() && self.artifacts_modify(bearer) {
                deeds.push((artifact.id, artifact.sq, bearer.controller));
            }
        }
        deeds.sort_unstable();
        for (_, sq, player) in deeds {
            if let Some(site) = &mut self.sites[sq as usize]
                && !site.card.resists_deed()
            {
                site.lend_to(player);
            }
        }
    }

    pub(crate) fn site_affinity(
        &self,
        s: &Site,
        auras: &WaterAuras,
        silence: &mut Option<u32>,
    ) -> Thresholds {
        // Elemental affinity in the site frame is a characteristic.
        let square = bit(s.sq);
        let silenced = *silence.get_or_insert_with(|| self.site_silence_mask()) & square != 0;
        let flooded = auras.dried & square == 0 && (auras.flooded & square != 0 || s.latest_flood().is_some());
        let mut affinity = crate::catalog::sites_auras::site_affinity_override(
            self,
            s,
            s.affinity(),
            silenced,
            flooded,
        );
        if auras.fate & square != 0 {
            affinity = Thresholds {
                water: affinity.water,
                ..Thresholds::default()
            };
        }
        if auras.dried & square != 0 {
            affinity.water = 0;
        } else if auras.flooded & square != 0
            || s.latest_flood().is_some()
            || (s.card.supplies_water_while_active() && !silenced)
        {
            affinity.water = affinity.water.max(1);
        }
        affinity
    }

    /// Whether artifacts can change this unit's power or abilities. A unit Protected from them can't
    /// be modified by them, its own equipment included (Codex, Protected from X).
    pub(crate) fn artifacts_modify(&self, unit: &Unit) -> bool {
        !self.unit_protected_from_non_unit(unit) && !self.unit_cannot_be_modified(unit)
    }

    /// Functional equipment physically attached to a bearer. Animated forms
    /// can grant bearer abilities but cannot be dropped or returned as gear.
    pub(crate) fn active_equipment(&self, id: u16) -> impl Iterator<Item = &Artifact> {
        self.realm.equipment_of(id)
            .filter(|artifact| !self.artifact_silenced_by_acid_rain(artifact))
    }

    /// Functional artifacts this unit bears, its own animated form included.
    pub(crate) fn borne_artifacts<'a>(&'a self, unit: &Unit) -> impl Iterator<Item = &'a Artifact> {
        let id = unit.id;
        let own = super::animation::form(self, id)
            .filter(|f| !unit.silenced && !self.artifact_silenced_by_acid_rain(&f.artifact))
            .map(|f| &f.artifact);
        self.active_equipment(id).chain(own)
    }

    /// The borne artifacts that can change this unit. Its own form is a unit, so protection from
    /// artifacts doesn't stop it.
    pub(crate) fn active_bearer_artifacts<'a>(&'a self, unit: &Unit) -> impl Iterator<Item = &'a Artifact> {
        let (id, protected) = (unit.id, self.unit_protected_from_non_unit(unit));
        self.borne_artifacts(unit).filter(move |artifact| !protected || artifact.carried_by != Some(id))
    }

    pub(crate) fn bears_active(&self, unit: &Unit, grants: impl Fn(CardId) -> bool) -> bool {
        self.active_bearer_artifacts(unit)
            .any(|artifact| grants(artifact.card))
    }

    /// Protection applies to effects on this unit. Sites still count it and affect its player.
    pub(crate) fn unit_ignores_site_abilities(&self, unit: &Unit) -> bool {
        use crate::generated_rule_permissions::EquipmentRule;
        self.unit_protected_from_non_unit(unit)
            || crate::catalog::permanent_actions::ignores_sites(unit)
            || self.bears_active(unit, |c| c.equipment_rule() == Some(EquipmentRule::BearerIgnoresSites))
            || crate::catalog::minion_conditions::allies_protect_from_sites(self, unit)
    }

    pub fn movement_range(&self, unit: &Unit) -> u8 {
        let base = crate::abilities_layer::active_sources(self, unit).into_iter()
            .fold(1u8, |range, card| range.saturating_add(card.def().movement));
        if self.unit_cannot_be_modified(unit) {
            return base;
        }
        let bonus = (unit.temp_movement.max(0) as u8)
            .saturating_add(crate::catalog::artifacts_avatars::movement_bonus(self, unit))
            .saturating_add(crate::catalog::marked_document::movement(self, unit));
        base.saturating_add(bonus)
    }

    // "Lose" prevents a later grant, including movement inherited from a mount.
    fn apply_keyword_losses(&self, unit: &Unit, keywords: &mut Keywords) {
        if crate::turn::aura::entangles(self, unit) && !self.unit_cannot_be_modified(unit) {
            keywords.0 &= !Keywords::AIRBORNE;
            keywords.0 |= Keywords::IMMOBILE;
        }
        if !unit.is_avatar
            && keywords.has(Keywords::AIRBORNE)
            && !self.unit_cannot_be_modified(unit)
            && self.units.iter().any(|source| {
                source.id != unit.id
                    && crate::abilities_layer::has_active_rule(self, source, |card| card.grounds_other_minions())
            })
        {
            keywords.0 &= !Keywords::AIRBORNE;
        }
    }

    fn nearby_charge_grant(&self, recipient: &Unit) -> bool {
        use crate::generated_cards::{
            FAERIE_MINION_TYPE, GIANT_MINION_TYPE, SPIRIT_MINION_TYPE, charge_rule,
        };
        self.units.iter().any(|source| {
            let applies = match charge_rule(source.card) {
                Some(ChargeRule::NearbyAlliedGiants) => {
                    source.before_conditional_control() == recipient.before_conditional_control()
                        && self.belongs_to(recipient, GIANT_MINION_TYPE)
                }
                Some(ChargeRule::OtherNearbySpiritsAndFaeries) => {
                    source.id != recipient.id
                        && self.belongs_to(recipient, SPIRIT_MINION_TYPE | FAERIE_MINION_TYPE)
                }
                _ => false,
            };
            applies
                && !source.silenced
                && !source.is_disabled()
                && geometry::in_proximity(self, source, recipient, true)
        }) || self.artifact_sources().any(|source| {
            matches!(charge_rule(source.card), Some(ChargeRule::NearbyMinions))
                && !self.artifact_silenced_by_acid_rain(&source)
                && geometry::overlaps_area(
                    self,
                    recipient,
                    Loc {
                        sq: source.sq,
                        region: source.region,
                    },
                    nearby_mask(source.sq, self.edges_connected()),
                )
        })
    }

    fn nearby_charge_loss(&self, recipient: &Unit) -> bool {
        self.sites.iter().flatten().any(|source| {
            matches!(
                crate::generated_cards::charge_rule(source.card),
                Some(ChargeRule::SuppressOnNearbySites)
            ) && !source.is_rubble
                && !self.site_is_silenced(source.sq)
                && geometry::locations(self, recipient).any(|at| {
                    at.region == Region::Surface
                        && nearby_mask(source.sq, self.edges_connected()) & bit(at.sq) != 0
                })
        })
    }

    fn occupies_tower_surface(&self, unit: &Unit) -> bool {
        geometry::locations(self, unit).any(|at| {
            at.region == Region::Surface
                && self.sites[usize::from(at.sq)].is_some_and(|site| {
                    !site.is_rubble && crate::generated_cards::is_tower_site(site.card)
                })
        })
    }

    pub(crate) fn has_tower_abilities(&self, unit: &Unit) -> bool {
        has_active_rule(self, unit, |card| matches!(
            crate::generated_cards::position_power_rule(card), Some(PositionPower::AtopTower(_))
        ))
            && !self.unit_cannot_be_modified(unit)
            && self.occupies_tower_surface(unit)
    }

    /// Independent grants of Spellcaster have no elemental or rarity
    /// restriction. A restricted printed ability governs only its own casts.
    fn gains_spellcaster(&self, unit: &Unit) -> bool {
        unit.extra_keywords.union(unit.temp_keywords).has(Keywords::SPELLCASTER)
            || self.has_tower_abilities(unit)
            || crate::catalog::sites_auras::site_grants_spellcaster(self, unit)
            || crate::catalog::artifacts_avatars::mix_grants_spellcaster(self, unit)
            || crate::catalog::equipment_rules::bearer_grants_spellcaster(self, unit)
    }

    fn granted_keywords(&self, unit: &Unit) -> Keywords {
        if self.resists_modification(unit) {
            return unit.printed_keywords();
        }
        if self.bears_active(unit, CardId::locks_bearer_modifiers) {
            return Keywords::default();
        }
        let mut kw = bound_keywords(self, unit);
        if super::animation::form(self, unit.id).is_some() {
            kw.0 |= Keywords::AUTOMATON;
        }
        if unit.card.animates_as_flying_automaton() && !unit.silenced {
            kw.0 |= Keywords::AIRBORNE | Keywords::AUTOMATON;
        }
        if self.gains_spellcaster(unit) || (!unit.silenced && unit.card.innate_spellcaster()) {
            kw.0 |= Keywords::SPELLCASTER;
        }
        kw.0 |= crate::catalog::equipment_rules::grants_bearer_keywords(self, unit).0;
        kw.0 |= match unit.mutation {
            Some(Mutation::Airborne) => Keywords::AIRBORNE,
            Some(Mutation::Lethal) => Keywords::LETHAL,
            _ => 0,
        };
        for artifact in self.active_bearer_artifacts(unit) {
            kw.0 |= crate::generated_cards::bearer_keywords(artifact.card, !unit.is_avatar);
            if artifact.card.elemental_bearer_spellcaster().is_some() {
                kw.0 |= Keywords::SPELLCASTER;
            }
        }
        if unit.ward && ward_benefits(self, unit).any(|benefit| matches!(benefit, WardBenefit::AirborneAndPower(_))) {
            kw.0 |= Keywords::AIRBORNE;
        }
        kw
    }

    pub(crate) fn spell_prohibited(&self, spell: CardId) -> bool {
        self.prohibited_spells.iter().any(|&(_, id)| id == spell)
    }

    pub(crate) fn permits_cast(&self, unit: &Unit, spell: CardId) -> bool {
        if unit.silenced || unit.is_disabled() || self.spell_prohibited(spell) { return false; }
        // Tabula Rasa silences a minion that bears it. An Avatar can't be silenced and still casts.
        if !unit.is_avatar && self.bears_active(unit, crate::cards::CardId::locks_bearer_modifiers) {
            return false;
        }
        if crate::catalog::collection_access::collection_grant(self, unit.id, Some(spell)) {
            return true;
        }
        let native = unit.is_avatar
            || unit.printed_keywords().has(Keywords::SPELLCASTER)
            || unit.card.innate_spellcaster();
        if native && unit.card.permits_spell(spell) {
            return true;
        }
        // Vivien the Enchantress has a printed "Spellcaster" from another minion (her FAQ).
        if crate::abilities_layer::may_borrow(self, unit)
            && crate::abilities_layer::granted(self, unit).into_iter().any(|card| {
                card.def().keywords.has(Keywords::SPELLCASTER) && card.permits_spell(spell)
            })
        {
            return true;
        }
        if self.unit_cannot_be_modified(unit) {
            return false;
        }
        self.gains_spellcaster(unit) || self.active_bearer_artifacts(unit).any(|artifact| {
            artifact.card
                .elemental_bearer_spellcaster()
                .is_some_and(|element| spell.def().thresholds.requires(element))
        })
    }

}

/// How a unit's silence or disable state can change along a movement preview.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum MovementProjection {
    /// Moving cannot change silence or location-based disables.
    None,
    /// Only WATERBOUND / LANDBOUND terrain membership can change `location_disabled`,
    /// and moving the unit cannot change the realm's terrain masks.
    BoundOnly(Keywords),
    /// Full passive-layer preview is required.
    Full,
}

impl GameState {
    pub(crate) fn unit_affects_terrain(&self, unit: &Unit) -> bool {
        unit.granted_flood
            || unit.granted_suppresses_affinity
            || unit.granted_angel
            || crate::catalog::minion_modifiers::floods_occupied_sites(unit.card)
            || crate::catalog::minion_combat::suppresses_affinity(unit.card)
            || crate::generated_effects::affinity_bonus(unit.card).is_some()
            || unit.card.site_transform().is_some()
            || unit.minion_types() & crate::generated_cards::ANGEL_MINION_TYPE != 0
    }

    /// Only ongoing restrictions that can change with the mover's location
    /// require a preview. A unit travelling along a path is never at rest.
    pub(crate) fn movement_projection(&self, unit: &Unit) -> MovementProjection {
        use crate::catalog::sites_auras::SiteAuraStaticRule;
        use crate::sites::rules::{AuraFieldRule, NearbySiteEffect};
        if unit.is_avatar {
            return MovementProjection::None;
        }
        let complex = unit.ongoing_silence
            || self.auras.iter().any(|aura| {
                aura.card.silences_area()
                    || aura.card.site_aura_static_rule() == Some(SiteAuraStaticRule::DisableSurfacePermanents)
                    || aura.card.aura_field_rule() == Some(AuraFieldRule::MidsummerFaerieMortal)
            })
            || self.site_modifiers.area_mask(NearbySiteEffect::SilenceMinionsAtop) != 0
            || self.site_modifiers.area_mask(NearbySiteEffect::DisableMinionsAtop) != 0
            || self.units.iter().any(|source| {
                source.card.silences_by_timestamp() || self.disables_above(source)
            })
            || has_rule(self, unit, |card| {
                card.requires_disable_check() || card.requires_adjacent_spellcaster()
            })
            || crate::catalog::artifacts_avatars::has_cold_iron_rod(self)
            // Protection from sites can end where the unit goes.
            || crate::catalog::site_modifiers::bower_of_bliss_active(self);
        if complex {
            return MovementProjection::Full;
        }
        let bound = bound_keywords(self, unit);
        if !bound.has(Keywords::WATERBOUND | Keywords::LANDBOUND) {
            return MovementProjection::None;
        }
        if self.unit_cannot_be_modified(unit)
            || crate::catalog::artifacts_avatars::cannot_be_disabled(unit)
        {
            return MovementProjection::None;
        }
        if unit.location_disabled
            || unit.carried_by.is_some()
            || self.realm.has_cargo(unit.id)
            || crate::abilities_layer::may_borrow(self, unit)
            || self.unit_affects_terrain(unit)
            || self.units.iter().any(|u| crate::resting::watches_rest(self, u))
        {
            return MovementProjection::Full;
        }
        MovementProjection::BoundOnly(bound)
    }
}

impl GameState {

    fn refresh_disables(&mut self, bound: &[usize]) {
        let has_bound_keywords =
            |unit: &Unit| bound_keywords(self, unit).has(Keywords::WATERBOUND | Keywords::LANDBOUND);
        if !self.units.iter().any(|unit| {
            unit.location_disabled || unit.held_disabled
                || crate::resting::watches_rest(self, unit)
                || has_bound_keywords(unit)
                || self.disables_above(unit)
                || has_rule(self, unit, CardId::requires_adjacent_spellcaster)
                || crate::catalog::sites_auras::aura_disables_unit(self, unit)
                || crate::catalog::site_modifiers::unit_disabled_by_site(self, unit)
                || has_rule(self, unit, CardId::requires_disable_check)
                || unit.carried_by.is_some()
                || self.minion_flights.cocooned.contains(&unit.id)
        }) && !crate::catalog::artifacts_avatars::has_cold_iron_rod(self)
            && !crate::catalog::equipment_rules::has_disabling_artifact(self)
            && !crate::catalog::minion_turn_choices::has_frozen_targets(self) {
            return;
        }
        let terrain = self
            .units
            .iter()
            .any(has_bound_keywords)
            .then(|| self.terrain_masks());
        let spider_squares = self
            .units
            .iter()
            .filter(|unit| {
                self.disables_above(unit)
                    && !terrain.is_some_and(|terrain| bound_disabled(self, unit, terrain))
            })
            .flat_map(|spider| geometry::locations(self, spider))
            .filter(|at| at.region == Region::Underground)
            .fold(0, |squares, at| squares | bit(at.sq));
        let mut disabled = Slots::of(&self.units, |unit| {
            let in_disabled_location = !unit.is_avatar
                && (terrain.is_some_and(|terrain| bound_disabled(self, unit, terrain))
                    || (spider_squares != 0 && spider_squares & geometry::sites_atop(self, unit) != 0))
                && !self.unit_cannot_be_modified(unit)
                && !crate::catalog::artifacts_avatars::cannot_be_disabled(unit);
            in_disabled_location || self.disabled_from_outside(unit)
        });
        let resting = crate::resting::disabled_slots(self, &disabled, None);
        disabled.extend(resting.iter());
        // Ignore the previous derived flag, but respect independent disables.
        for &index in bound {
            let spirit = &self.units[index];
            if spirit.silenced || self.unit_cannot_be_modified(spirit) {
                continue;
            }
            if !self.units.iter().enumerate().any(|(slot, ally)| {
                ally.controller == spirit.controller
                    && geometry::in_proximity(self, spirit, ally, false)
                    && !disabled.contains(slot)
                    && !ally.independently_disabled()
                    && ((!ally.silenced && ally.is_avatar)
                        || self.granted_keywords(ally).has(Keywords::SPELLCASTER))
            }) && !crate::casting::fixtures(self, spirit.controller).any(|(caster, at)| {
                geometry::locations(self, spirit).any(|from| {
                    crate::grid::adjacent_area(from.sq, self.edges_connected()) & bit(at.sq) != 0
                        && caster.shares_region(self, at, from)
                })
            }) {
                disabled.insert(index);
            }
        }
        for (index, unit) in self.units.iter_mut().enumerate() {
            unit.location_disabled = disabled.contains(index);
        }
    }

    fn resists_modification(&self, unit: &Unit) -> bool {
        unit.card.resists_modification()
            || (crate::abilities_layer::may_borrow(self, unit)
                && crate::abilities_layer::granted(self, unit).into_iter().any(CardId::resists_modification))
    }

    pub(crate) fn unit_cannot_be_modified(&self, unit: &Unit) -> bool {
        self.resists_modification(unit) || self.bears_active(unit, CardId::locks_bearer_modifiers)
    }

    #[inline]
    pub fn unit_keywords(&self, u: &Unit) -> Keywords {
        self.keywords_with(u, None)
    }

    fn keywords_with(&self, u: &Unit, board: Option<&BoardEvaluation<'_>>) -> Keywords {
        // Resolve a chain from its outermost mount inwards. Each passenger
        // inherits only movement, after the mount's own losses and grants.
        let mut inherited = 0;
        if u.carried_by.is_some() {
            const MOVEMENT: u32 =
                Keywords::AIRBORNE | Keywords::BURROWING | Keywords::SUBMERGE | Keywords::VOIDWALK;
            let mut carriers = SmallVec::<[&Unit; 2]>::new();
            let mut parent = u.carried_by;
            while let Some(slot) = parent.and_then(|id| self.unit_index(id)) {
                let carrier = &self.units[slot];
                if carrier.is_disabled() || carriers.len() >= self.units.len() {
                    break;
                }
                carriers.push(carrier);
                parent = carrier.carried_by;
            }
            for carrier in carriers.into_iter().rev() {
                inherited = self.keywords_on(carrier, board, inherited).0 & MOVEMENT;
            }
        }
        self.keywords_on(u, board, inherited)
    }

    fn keywords_on(&self, u: &Unit, board: Option<&BoardEvaluation<'_>>, inherited: u32) -> Keywords {
        let burrowing = |unit: &Unit| crate::casting::minion::granted_burrowing(
            self, unit, board.map(|view| (view.terrain.all_minions_burrow, view.digging)),
        );
        if u.is_disabled() {
            return Keywords::default();
        }
        let mut kw = self.granted_keywords(u);
        // Marks survive silence. Consumed marks cannot reappear from printed text.
        kw.0 &= !(Keywords::STEALTH | Keywords::WARD);
        if u.stealth {
            kw.0 |= Keywords::STEALTH;
        }
        if u.ward {
            kw.0 |= Keywords::WARD;
        }
        if u.card.intrinsic_voidwalk() || crate::catalog::permanent_actions::occupies_safely(u) {
            kw.0 |= Keywords::VOIDWALK;
        }
        if self.unit_cannot_be_modified(u) {
            return kw;
        }
        kw.0 |= crate::catalog::borrowed_abilities::eaten_keywords(self, u);
        if !kw.has(Keywords::IMMOBILE)
            && self.bears_active(u, |card| crate::generated_cards::immobile_below(card).is_some_and(|limit| self.unit_power(u) < limit))
        {
            kw.0 |= Keywords::IMMOBILE;
        }
        if u.burrowed_safely && u.region == Region::Underground {
            kw.0 |= Keywords::BURROWING | Keywords::IMMOBILE;
        }
        if !kw.has(Keywords::BURROWING) && burrowing(u) {
            kw.0 |= Keywords::BURROWING;
        }
        if !kw.has(Keywords::VOIDWALK) && crate::catalog::special_actions::temporary_voidwalk(self, u) {
            kw.0 |= Keywords::VOIDWALK;
        }
        kw.0 |= crate::catalog::site_modifiers::site_granted_keywords(self, u, board.map(|view| view.hellmouth)).0;
        kw.0 |= inherited;
        if !u.is_avatar {
            crate::catalog::minion_modifiers::conditional_keywords(self, u, &mut kw);
            crate::catalog::minion_conditions::conditional_keywords(self, u, &mut kw);
            crate::catalog::minion_restrictions::conditional_keywords(self, u, &mut kw);
            crate::catalog::minion_flights::conditional_keywords(self, u, &mut kw);
            if !kw.has(Keywords::CHARGE)
                && (self.nearby_charge_grant(u)
                    || crate::catalog::minion_combat::charge_from_cemetery(self, u))
            {
                kw.0 |= Keywords::CHARGE;
            }
            if kw.has(Keywords::CHARGE) && self.nearby_charge_loss(u) {
                kw.0 &= !Keywords::CHARGE;
            }
        }
        self.apply_keyword_losses(u, &mut kw);
        if kw.has(Keywords::IMMOBILE)
            && crate::abilities_layer::has_active_rule(self, u, crate::catalog::minion_combat::immune_to_immobilization_and_disable)
        {
            kw.0 &= !Keywords::IMMOBILE;
        }
        if self.immediate_magic.empowerment[usize::from(u.before_conditional_control())] > 0 {
            kw.0 |= Keywords::CHARGE;
            kw.0 &= !Keywords::IMMOBILE;
        }
        kw
    }

    pub(crate) fn unit_protected_from_magic(&self, unit: &Unit) -> bool {
        self.unit_protected_from_non_unit(unit)
            || self.unit_has_magic_protection(unit)
    }

    pub(crate) fn unit_has_magic_protection(&self, unit: &Unit) -> bool {
        (self.unit_keywords(unit).has(Keywords::MAGIC_PROTECTED)
            && !crate::catalog::minion_drags::ice_melted(self, unit))
            || self.bears_active(unit, crate::cards::CardId::protects_from_magic)
            || crate::catalog::artifacts_avatars::undead_in_arcade_row(self, unit)
            || crate::catalog::minion_drags::ice_protected(self, unit)
    }

    pub(crate) fn avatar_protected_from_site(&self, player: PlayerId) -> bool {
        self.avatar_of(player).is_some_and(|avatar| {
            self.unit_ignores_site_abilities(avatar)
        })
    }

    pub(crate) fn avatar_protected_from_non_unit(&self, player: PlayerId) -> bool {
        self.avatar_of(player).is_some_and(|avatar| self.unit_protected_from_non_unit(avatar))
    }

    pub(crate) fn unit_protected_from_non_unit(&self, unit: &Unit) -> bool {
        self.nearby_protection.iter().any(|protection| {
            if protection.controller != unit.controller {
                return false;
            }
            let Some(site) = protection.source.find(self).filter(|site| !site.is_rubble) else {
                return false;
            };
            let sq = site.sq;
            let area = nearby_mask(sq, self.edges_connected());
            if geometry::overlaps_area(self, unit, Loc { sq, region: Region::Surface }, area) {
                return true;
            }
            let subsurface = geometry::portion_location(
                sq,
                Loc { sq, region: Region::Underground },
                self.terrain_without_burrowing(),
            );
            geometry::overlaps_area(self, unit, subsurface, area)
        })
    }

    pub(crate) fn unit_elements(&self, unit: &Unit) -> Elements {
        // Azuridge's fire frame remains when its printed all-elements ability is inactive.
        if let Some(crate::generated_rule_permissions::UnitTrait::AllTypesAndElements { suppressed_elements }) = unit.card.unit_trait() && (unit.silenced || unit.is_disabled()) {
            Elements(suppressed_elements)
        } else {
            unit.card.def().elements
        }
    }

    fn named_power(&self, unit: &Unit) -> i16 {
        use crate::generated_cards::named_power;
        let count = active_cards(self, unit).into_iter().map(|card| match named_power(card) {
            Some(NamedPower::Nearby { name, .. }) => self
                .units
                .iter()
                .filter(|other| {
                    other.id != unit.id
                        && (other.card == name
                            || has_active_rule(self, other, |card| matches!(
                                named_power(card),
                                Some(NamedPower::Nearby { name: alias, shares_name: true }) if alias == name
                            )))
                        && geometry::in_proximity(self, unit, other, true)
                })
                .count(),
            Some(NamedPower::Cemetery(name)) => {
                let controller = unit.before_conditional_control();
                self.controlled_cemetery(controller)
                    .iter()
                    .filter(|&&card| card == name)
                    .count()
            }
            None => 0,
        }).sum::<usize>();
        i16::try_from(count).unwrap_or(i16::MAX)
    }

    fn position_power(&self, unit: &Unit) -> i16 {
        let controller = unit.before_conditional_control();
        let rules = active_cards(self, unit).into_iter()
            .filter_map(crate::generated_cards::position_power_rule);
        rules.map(|rule| match rule {
            PositionPower::AtopTower(amount) => amount * i16::from(self.occupies_tower_surface(unit)),
            PositionPower::BackRowWithoutRoyalty(amount) => {
                let in_back_row = geometry::squares(geometry::occupied_squares(unit))
                    .any(|sq| forward_row(sq, controller) == 0);
                let royalty_nearby = in_back_row && self.units.iter().any(|royal| {
                    royal.card.is_royalty() && geometry::in_proximity(self, unit, royal, true)
                });
                amount * i16::from(in_back_row && !royalty_nearby)
            }
            PositionPower::FurthestForward(amount) => {
                let row = foremost_row(unit, controller);
                let alone = !self.units.iter().any(|other| {
                    other.id != unit.id
                        && other.before_conditional_control() == controller
                        && foremost_row(other, controller) >= row
                });
                amount * i16::from(alone)
            }
        }).sum()
    }

    fn terrain_power(&self, unit: &Unit, board: Option<&BoardEvaluation<'_>>) -> i16 {
        use TerrainPower::*;
        let occupied = geometry::occupied_squares(unit);
        let rules = active_cards(self, unit).into_iter()
            .filter_map(crate::generated_cards::terrain_power);
        rules.map(|rule| (match rule {
            VoidInRow => {
                let terrain = board.map_or_else(|| self.terrain_masks(), BoardEvaluation::terrain);
                let rows = geometry::squares(occupied).fold(0, |rows, sq| {
                    let first = usize::from(sq) / GRID_W * GRID_W;
                    rows | (((1u32 << GRID_W) - 1) << first)
                });
                (rows & (terrain.void | terrain.void_overlap)).count_ones()
            }
            BodyOfWater | SpanOfLand => {
                let terrain = board.map_or_else(|| self.terrain_masks(), BoardEvaluation::terrain);
                let sites = if matches!(rule, BodyOfWater) {
                    terrain.water
                } else {
                    terrain.land
                };
                crate::grid::connected_sites(sites, occupied, terrain.wrap).count_ones()
            }
            AdjacentSites => {
                let wrap = self.edges_connected();
                let area = geometry::squares(occupied).fold(occupied, |area, sq| {
                    area | adjacent_mask(sq, wrap)
                });
                geometry::squares(area)
                    .filter(|&sq| self.sites[usize::from(sq)].is_some())
                    .count() as u32
            }
            NearbyEarthSites => {
                let wrap = self.edges_connected();
                let area = geometry::squares(occupied).fold(0, |area, sq| {
                    area | nearby_mask(sq, wrap)
                });
                let auras = crate::sites::rules::water_auras(self);
                let mut silence = None;
                geometry::squares(area)
                    .filter_map(|sq| self.sites[usize::from(sq)].as_ref())
                    .filter(|site| {
                        !crate::courts::site_is_disabled(self, site)
                            && self.site_affinity(site, &auras, &mut silence).earth > 0
                    })
                    .count() as u32
            }
        }) as i16).sum()
    }

    fn static_power(&self, unit: &Unit) -> i16 {
        use StaticPowerRule::*;
        use crate::generated_cards::static_power_rule;

        let controller = unit.before_conditional_control();
        let artifact_grants = self.artifact_sources().filter(|artifact| {
            let Some(rule) = static_power_rule(artifact.card) else {
                return false;
            };
            if self.artifact_silenced_by_acid_rain(artifact) {
                return false;
            }
            match rule {
                UncontestedNearbyAllies => {
                    let side = self.artifact_controller_with(artifact, Unit::before_conditional_control);
                    let at = Loc { sq: artifact.sq, region: artifact.region };
                    side == Some(controller)
                        && geometry::overlaps_area(self, unit, at, nearby_mask(at.sq, self.edges_connected()))
                        && !self.units.iter().any(|enemy| {
                            enemy.before_conditional_control() != controller
                                && geometry::occupies(self, enemy, at)
                        })
                }
                NearbyOrdinaryAlliesOfOrdinaryBearer => {
                    let bearer = artifact.carried_by.and_then(|id| self.unit_index(id))
                        .map(|slot| &self.units[slot]);
                    unit.card.def().rarity == Rarity::Ordinary
                        && bearer.is_some_and(|bearer| {
                            bearer.card.def().rarity == Rarity::Ordinary
                                && !bearer.is_disabled()
                                && self.artifacts_modify(bearer)
                                && bearer.before_conditional_control() == controller
                                && geometry::in_proximity(self, bearer, unit, true)
                        })
                }
                EvilHere => false,
            }
        }).count();

        let site_grants = geometry::locations(self, unit).filter(|at| {
            if at.region == Region::Void {
                return false;
            }
            self.sites[usize::from(at.sq)].is_some_and(|site| {
                matches!(static_power_rule(site.card), Some(EvilHere))
                    && crate::catalog::sites_auras::ground_affects(self, &site, unit)
            })
        }).count();

        i16::try_from(artifact_grants + site_grants).unwrap_or(i16::MAX)
    }

    fn ward_power(&self, unit: &Unit) -> i16 {
        ward_benefits(self, unit).map(|benefit| match benefit {
            WardBenefit::RealmPower(amount) => {
                let unit_wards = self.units.iter().filter(|warded| warded.ward).count();
                let site_wards = self.sites.iter().flatten().filter(|site| site.ward).count();
                amount.saturating_mul((unit_wards + site_wards) as i16)
            }
            WardBenefit::AirborneAndPower(amount) => amount * i16::from(unit.ward),
        }).sum()
    }

    // Both halves use the same base-setting and additive layers. Clamp only
    // after every applicable modifier, before checking damage or control.
    pub fn effective_stats(&self, unit: &Unit) -> (i16, i16) {
        self.stats_with(unit, None)
    }

    fn stats_with(&self, unit: &Unit, board: Option<&BoardEvaluation<'_>>) -> (i16, i16) {
        let card = unit.card.def();
        let printed = if let Some(form) = super::animation::form(self, unit.id) {
            (form.power(), form.power())
        } else if unit.card.animates_as_flying_automaton() && !unit.silenced {
            (5, 5)
        } else if let Some(power) = unit.animist_spirit_power {
            (power, power)
        } else if let Some(power) = crate::catalog::stitch::parts_power(self, unit) {
            (power, power)
        } else if card.card_type == crate::cards::CardType::Aura {
            let cost = i16::from(card.cost.unwrap_or(0));
            (cost, cost)
        } else {
            (i16::from(card.attack.unwrap_or(0)), i16::from(card.defence.unwrap_or(1)))
        };
        if self.unit_cannot_be_modified(unit) {
            return printed;
        }
        let base = if unit.shrink_until.is_some() || crate::catalog::minion_modifiers::zero_power(self, unit) {
            (0, 0)
        } else {
            printed
        };
        let mut delta = i16::from(unit.power_mod)
            + unit.inherited.map_or(0, |(_, card)| {
                // Added power isn't a printed ability, so Silence and Disable leave it.
                let d = card.def();
                (i16::from(d.attack.unwrap_or(0)) + i16::from(d.defence.unwrap_or(0))) / 2
            })
            + i16::from(unit.temp_power)
            + self.position_power(unit)
            + crate::catalog::minion_drags::power_bonus(self, unit);
        if unit.mutation == Some(Mutation::Power) && let Some(crate::generated_rule_permissions::RandomEvent::StartMutation{power,..})=unit.card.random_event() {
            delta += power;
        }
        for a in self.active_bearer_artifacts(unit) {
            delta += match crate::generated_cards::bearer_power(a.card) {
                BearerPower::Fixed(amount) => amount,
                BearerPower::AfterKill(amount) => if unit.killed_minion { amount } else { 0 },
                BearerPower::ElementCount => self.unit_elements(unit).0.count_ones() as i16,
            };
        }
        if let Some(board) = board {
            for &(source, selector, amount) in &board.grants {
                if selector.matches(self, source, unit) { delta += amount; }
            }
        } else {
            for source in &self.units {
                for (selector, amount) in active_grants(self, source) {
                    if selector.matches(self, source, unit) { delta += amount; }
                }
            }
        }
        let delta = delta
            .saturating_add(self.terrain_power(unit, board))
            .saturating_add(geometry::growth_power(self, unit))
            .saturating_add(self.static_power(unit))
            .saturating_add(self.named_power(unit))
            .saturating_add(self.ward_power(unit))
            .saturating_add(crate::catalog::sites_auras::aura_power_bonus(self, unit))
            .saturating_add(crate::catalog::minion_modifiers::static_power_delta(self, unit))
            .saturating_add(crate::catalog::minion_conditions::static_power_delta(self, unit))
            .saturating_add(match board {
                Some(view) => view.water_bonus(unit),
                None => crate::catalog::minion_combat::lord_of_unland_bonus(self, unit),
            })
            .saturating_add(crate::catalog::equipment_rules::bearer_power_bonus(self, unit))
            .saturating_add(crate::catalog::site_triggers::road_to_perdition_power_bonus(self, unit.id))
            .saturating_add(i16::from(
                self.immediate_magic.empowerment[usize::from(unit.before_conditional_control())],
            ));
        let penalty = self.witch_curses.power_penalty(unit);
        let apply = |value: i16| value.saturating_add(delta).saturating_sub(penalty).max(0);
        let mut stats = (apply(base.0), apply(base.1));
        for effect in self.warps.iter().filter(|effect| effect.unit_id == unit.id) {
            let multiplier = crate::generated_cards::turn_power_factor(effect.card);
            stats.0 = stats.0.saturating_mul(multiplier);
            stats.1 = stats.1.saturating_mul(multiplier);
        }
        if crate::catalog::sites_auras::site_sets_zero_power(self, unit)
        {
            return (0, 0);
        }
        stats
    }

    pub fn unit_attack(&self, unit: &Unit) -> i16 {
        self.effective_stats(unit).0
    }
    pub fn unit_defence(&self, unit: &Unit) -> i16 {
        self.effective_stats(unit).1
    }
    pub fn unit_power(&self, unit: &Unit) -> i16 {
        let (attack, defence) = self.effective_stats(unit);
        ((i32::from(attack) + i32::from(defence)) / 2) as i16
    }

    /// Keep every tied minion in input order for the active player's choice.
    /// The event supplies its own candidates, including any last-known units.
    pub(crate) fn ranked_minions<'a>(
        &self, rank: PowerRank, candidates: impl IntoIterator<Item = &'a Unit>,
    ) -> SmallVec<[u16; 4]> {
        let beats = match rank {
            PowerRank::Strongest => std::cmp::Ordering::Greater,
            PowerRank::Weakest => std::cmp::Ordering::Less,
        };
        let mut best = None;
        let mut tied = SmallVec::new();
        for unit in candidates {
            if unit.is_avatar { continue; }
            let power = self.unit_power(unit);
            if best.is_none_or(|prior| power.cmp(&prior) == beats) {
                best = Some(power);
                tied.clear();
            }
            if best == Some(power) {
                tied.push(unit.id);
            }
        }
        tied
    }

    /// Nothing that was done on this turn was done "this turn" any more. Whoever only lived by an
    /// effect that lasted for the turn has died by now, and that still happened on it.
    pub(crate) fn forget_turn(&mut self) {
        crate::catalog::card_memory::CardMemory::turn_over(self);
        for seat in &mut self.players {
            seat.plundered_cemetery.clear();
            seat.died_this_turn.clear();
        }
        for site in self.sites.iter_mut().flatten() {
            site.activated_this_turn = false;
            site.triggered_this_turn = false;
        }
        for unit in &mut self.units {
            unit.turn_actions = 0;
            unit.killed_for_last_turn = std::mem::take(&mut unit.killed_for_this_turn);
        }
        if let Some(modifiers) = self.site_modifiers.as_mut() { modifiers.turn_over(); }
        if let Some(choices) = self.minion_turn_choices.as_mut() { choices.turn_over(); }
        if self.minion_conditions.is_allocated() {
            crate::catalog::minion_conditions::turn_over(self);
        }
        self.drawn_this_turn = [0; 2];
        self.non_fire_casts = [false; 2];
        self.air_thresholds_cast_this_turn = [0; 2];
    }

    pub(crate) fn expire_end_effects(&mut self) {
        if self.minion_drags.is_allocated() {
            crate::catalog::minion_drags::expire_end(self);
        }
        crate::catalog::card_memory::CardMemory::effects_end(self);
        self.destination_cast_grants.clear();
        if let Some(m) = self.site_modifiers.as_mut() { m.expire_end(); }
        if let Some(m) = self.immediate_magic.as_mut() { m.expire_end(); }
        if let Some(m) = self.site_triggers.as_mut() { m.expire_end(); }
        if let Some(m) = self.collection_access.as_mut() { m.expire_end(); }
        if let Some(m) = self.zone_choices.as_mut() { m.expire_end(); }
        if self.minion_conditions.is_allocated() { crate::catalog::minion_conditions::on_turn_end(self); }
        if self.minion_entry.is_allocated() { crate::catalog::minion_entry::on_turn_end(self, self.active_player); }
        if self.minion_turn_choices.is_allocated() { crate::catalog::minion_turn_choices::on_turn_end(self); }
        if self.cast_costs.is_allocated() { crate::casting::costs::on_turn_end(self); }
        // Clear damage before expiring power bonuses or resolving after-turn hooks.
        for site in self.sites.iter_mut().flatten() {
            site.temporary_affinity = Thresholds::default();
            site.temporary_flood_at = None;
        }
        let mut returned = false;
        for unit in &mut self.units {
            if !unit.is_avatar {
                unit.damage = 0;
            }
            unit.temp_power = 0;
            unit.temp_keywords = Keywords::default();
            unit.temp_movement = 0;
            if std::mem::take(&mut unit.temp_silence) {
                unit.silenced = false;
            }
            returned |= unit.temp_control.take().is_some();
            unit.mutation = None;
            unit.suppress_disables = false;
        }
        if returned {
            self.refresh_ongoing_effects();
        }
    }

    pub(crate) fn expire_start_effects(&mut self, player: PlayerId) {
        self.expire_redirects(player);
        crate::ecs::forms::expire(self, player);
        if self.site_modifiers.as_mut().is_some_and(|m| m.expire_start(player))
            && let Some(avatar) = self.avatar_of_mut(player)
            && avatar.life > 0
        {
            avatar.deaths_door = false;
            avatar.door_turn = 0;
        }
        if let Some(m) = self.immediate_magic.as_mut() { m.expire_start(player); }
        crate::catalog::card_memory::CardMemory::turn_starts(self, player);
        self.nearby_protection.retain(|protection| protection.controller != player);
        if let Some(w) = self.witch_curses.as_mut() { w.begin_turn(player); }
        crate::courts::expire(self, player);
        for unit in &mut self.units {
            if let Some(mask) = unit.disable_until_start {
                let remaining = mask.get() & !(1 << player);
                unit.disable_until_start = std::num::NonZeroU8::new(remaining);
            }
            if let Some(mask) = unit.airborne_until_start {
                unit.airborne_until_start = std::num::NonZeroU8::new(mask.get() & !(1 << player));
            }
            if let Some(mask) = unit.shrink_until {
                let remaining = mask.get() & !(1 << player);
                unit.shrink_until = std::num::NonZeroU8::new(remaining);
            }
        }
        self.refresh_ongoing_effects();
    }
}
