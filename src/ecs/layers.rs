//! Ongoing effects. Resolve conditional abilities against their prerequisite
//! layer, never against the previous pass's final controller or disabled flag.
//! See data/kurio-rulings.json, ordering-ongoing-effects-the-layer-system.
use crate::cards::{CardId, Elements, Keywords, Rarity, Thresholds};
use crate::ecs::geometry;
use crate::grid::{GRID_H, GRID_W, Loc, Region, TerrainMasks, adjacent_mask, bit, nearby_mask};
use crate::sites::rules::WaterAuras;
use crate::state::{Artifact, GameState, Mutation, PlayerId, Site, Unit, burrowed_root_spider};
use smallvec::SmallVec;

use crate::ongoing::{Grant, Selector};
use crate::generated_cards::minion_grants;

fn active_grants(source: &Unit) -> impl Iterator<Item = (Selector, i16)> {
    minion_grants(source.card).iter().filter_map(|&grant| match grant {
        Grant::Power(selector, amount) if !source.silenced && !source.is_disabled() => Some((selector, amount)),
        _ => None,
    })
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
            if let Some(delta) = crate::catalog::minion_combat::water_bonus_source(unit) {
                let body = crate::catalog::minion_combat::water_body_mask(unit.sq, terrain);
                water_grants.push((unit, body, delta));
            }
            for (selector, amount) in active_grants(unit) {
                grants.push((unit, selector, amount));
            }
        }
        Self { state, terrain, owned, digging, hellmouth, grants, water_grants }
    }

    fn water_bonus(&self, unit: &Unit) -> i16 {
        if self.water_grants.is_empty() || unit.region == Region::Void {
            return 0;
        }
        let squares = geometry::occupied_squares(unit);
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





#[derive(Clone, Copy)]
enum SilenceSource {
    Sisters(usize),
    Aura(usize),
}

fn ward_benefit(unit: &Unit) -> Option<WardBenefit> {
    if unit.silenced || unit.is_disabled() {
        return None;
    }
    crate::generated_cards::ward_benefit(unit.card)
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


fn connected_sites(sites: u32, seeds: u32, wrap: bool) -> u32 {
    let mut frontier = sites & seeds;
    let mut connected = frontier;
    while frontier != 0 {
        let border =
            geometry::squares(frontier).fold(0, |border, sq| border | adjacent_mask(sq, wrap));
        frontier = border & sites & !connected;
        connected |= frontier;
    }
    connected
}

fn bound_keywords(unit: &Unit) -> Keywords {
    let mut keywords = unit.extra_keywords.union(unit.temp_keywords);
    if unit.airborne_until_start.is_some() || unit.resolving_flights.is_some() {
        keywords.0 |= Keywords::AIRBORNE;
    }
    if !unit.silenced {
        keywords = keywords.union(unit.printed_keywords());
    }
    keywords
}

fn bound_disabled(unit: &Unit, terrain: TerrainMasks) -> bool {
    // A terrain-bound ability continues to apply while it disables its bearer.
    let keywords = bound_keywords(unit);
    let occupied = geometry::occupied_squares(unit);
    (keywords.has(Keywords::WATERBOUND) && terrain.water & occupied == 0)
        || (keywords.has(Keywords::LANDBOUND) && terrain.land & occupied == 0)
}

impl Unit {
    pub(crate) fn passive_order(&self) -> u16 {
        self.passive_timestamp.unwrap_or(self.id)
    }
}

pub(crate) fn minion_types_are_evil(types: u32) -> bool {
    use crate::generated_cards::{DEMON_MINION_TYPE, MONSTER_MINION_TYPE, UNDEAD_MINION_TYPE};
    types & (DEMON_MINION_TYPE | MONSTER_MINION_TYPE | UNDEAD_MINION_TYPE) != 0
}

/// A control effect in Codex layer 4.
#[derive(Clone, Copy)]
enum ControlEffect {
    /// The unit's passive ability controls others.
    Others(Selector),
    /// Something gave this unit to a player.
    This(PlayerId),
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

    fn refresh_enemy_stealth(&mut self) {
        use crate::generated_cards::mark_loss_rule;
        if !self.units.iter().any(|unit| unit.stealth) {
            return;
        }
        for index in 0..self.units.len() {
            let target = &self.units[index];
            if target.stealth
                && self.units.iter().any(|source| {
                    source.controller != target.controller
                        && !source.silenced
                        && !source.is_disabled()
                        && match mark_loss_rule(source.card) {
                            Some(MarkLoss::NearbyEnemyStealth) => {
                                geometry::in_proximity(self, source, target, true)
                            }
                            Some(MarkLoss::RealmEnemyStealth) => true,
                            _ => false,
                        }
                })
            {
                self.units[index].stealth = false;
            }
        }
        self.refresh_watchtowers();
    }

    fn refresh_watchtowers(&mut self) {
        use crate::generated_cards::mark_loss_rule;
        if !self.units.iter().any(|unit| unit.stealth) {
            return;
        }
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

    fn refresh_nearby_ward_loss(&mut self) {
        use crate::generated_cards::mark_loss_rule;
        if !self.units.iter().any(|unit| unit.ward)
            && !self.sites.iter().flatten().any(|site| site.ward)
        {
            return;
        }
        let mut sources = SmallVec::<[usize; 4]>::new();
        for index in 0..self.units.len() {
            let unit = &self.units[index];
            if !unit.silenced && !unit.is_disabled()
                && matches!(mark_loss_rule(unit.card), Some(MarkLoss::NearbyWard))
            {
                sources.push(index);
            }
            if unit.ward && !self.can_bear_ward(unit) {
                self.units[index].ward = false;
            }
        }
        if sources.is_empty() {
            return;
        }
        let wrap = self.edges_connected();
        let covered_sites = sources
            .iter()
            .flat_map(|&index| geometry::squares(geometry::occupied_squares(&self.units[index])))
            .fold(0, |covered, square| covered | nearby_mask(square, wrap));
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
                        unit.passive_timestamp = order.next();
                    }
                }
            }
        }
        self.refresh_ongoing_effects();
    }

    pub(crate) fn artifact_carrying_bans(&self) -> [u32; 4] {
        let mut banned = [0; 4];
        for source in &self.artifacts {
            if source.card.def().keywords.has(Keywords::BLOCKS_CARRYING_HERE)
                && !self.artifact_silenced_by_acid_rain(source)
            {
                banned[source.region as usize] |= bit(source.sq);
            }
        }
        banned
    }

    /// Resolve derived properties from the underlying rows every time. Never
    /// feed the previous pass's controller or passive silence into a new pass.
    pub(crate) fn refresh_ongoing_effects(&mut self) {
        crate::catalog::special_actions::prune_voidwalk(self);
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
        let mut control = SmallVec::<[(usize, Option<Selector>); 4]>::new();
        let mut conditional_control = SmallVec::<[(u16, usize, Selector, i16); 2]>::new();
        let mut bound = SmallVec::<[usize; 2]>::new();
        let mut removal = false;
        for site in self.sites.iter_mut().flatten() {
            site.end_loan();
        }
        for (index, unit) in self.realm.units.iter_mut().enumerate() {
            unit.reset_control();
            if std::mem::take(&mut unit.ongoing_silence) {
                unit.silenced = unit.temp_silence;
            }
            if let Some((new_ctrl, ..)) = unit.temp_control {
                unit.controller = new_ctrl;
            }
            unit.suppress_disables = self.immediate_magic.empowerment[usize::from(unit.controller)] > 0;
            // Control that reads power waits for power modifiers. Other control
            // resolves before allied selectors, including a grant on the same source.
            let start = control.len();
            for &grant in minion_grants(unit.card) {
                match grant {
                    Grant::Control(selector, Some(limit)) =>
                        conditional_control.push((unit.passive_order(), index, selector, limit)),
                    Grant::Control(selector, None) => control.push((index, Some(selector))),
                    Grant::Power(..) => {}
                }
            }
            if control.len() == start && unit.mesmerism.is_some() {
                control.push((index, None));
            }
            if unit.card.requires_adjacent_spellcaster() {
                bound.push(index);
            }
            removal |= unit.card.silences_by_timestamp();
        }
        if removal
            || self.auras.iter().any(|aura| aura.card.silences_area())
            || self
                .artifacts
                .iter()
                .any(|a| a.card.silences_bearer())
            || self.site_modifiers.area_mask(crate::sites::rules::NearbySiteEffect::SilenceMinionsAtop) != 0
            || crate::catalog::site_modifiers::bower_of_bliss_active(self)
        {
            self.refresh_silence();
        }
        self.refresh_disables(&[]);
        let taken = self.taken_units();
        if !control.is_empty() || !taken.is_empty() {
            self.refresh_control(&control, &taken);
        }
        // Conditional disables depend on grants from the new controller.
        if !bound.is_empty() {
            self.refresh_disables(&bound);
        }
        self.refresh_nearby_ward_loss();
        conditional_control.retain(|entry| {
            let source = &self.units[entry.1];
            !source.silenced && !source.is_disabled()
        });
        conditional_control.sort_by_key(|&(order, slot, ..)| (order, slot));
        for (_, slot, selector, limit) in conditional_control {
            self.apply_control_grant(slot, selector, Some(limit));
        }
        self.refresh_deeds();
        crate::catalog::minion_conditions::apply_king_arthur_control(self);
        for unit in &mut self.realm.units {
            if (unit.ward || unit.stealth) && !unit.is_avatar && unit.is_disabled() {
                // Codex, Disabled: a disabled minion loses Stealth and Ward marks.
                unit.ward = false;
                unit.stealth = false;
            }
        }
        self.refresh_enemy_stealth();
        if self.release_lost_control() {
            // The unit's earlier controller is an input to every step above.
            self.refresh_ongoing_effects();
            return;
        }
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
    }

    /// Ends control that lasted while a minion had Stealth, or while its master was here.
    fn release_lost_control(&mut self) -> bool {
        let mut released = false;
        let mut idx = 0;
        while idx < self.immediate_magic.control_while_stealthed.len() {
            let (id, _, prev, _) = self.immediate_magic.control_while_stealthed[idx];
            let slot = self.unit_index(id);
            if slot.is_some_and(|slot| self.units[slot].stealth) {
                idx += 1;
                continue;
            }
            if let Some(slot) = slot {
                self.units[slot].set_base_control(prev);
                released = true;
            }
            self.immediate_magic.control_while_stealthed.remove(idx);
        }
        released | crate::catalog::identity_control::release_puppets(self)
    }

    fn refresh_silence(&mut self) {
        let mut sources = smallvec::SmallVec::<[(u16, SilenceSource); 4]>::new();
        for index in 0..self.units.len() {
            let u = &self.units[index];
            let locked = self.bears_active(u, crate::cards::CardId::locks_bearer_modifiers);
            if (locked || crate::catalog::equipment_rules::unit_silenced_by_artifact(self, u))
                && !u.card.resists_modification()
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
            } else if u.card.silences_by_timestamp() && !u.independently_disabled()
            {
                sources.push((u.passive_order(), SilenceSource::Sisters(index)));
            }
        }
        for (index, aura) in self.auras.iter().enumerate() {
            if aura.card.silences_area() {
                sources.push((aura.id, SilenceSource::Aura(index)));
            }
        }
        sources.sort_unstable_by_key(|&(timestamp, _)| timestamp);
        // Nothing a minion or aura does can stop a site's silence, so it lands
        // before any silencer it reaches applies (Codex: Ongoing Effects).
        self.silence_units(crate::catalog::site_modifiers::unit_silenced_by_site);
        for (_, source) in sources {
            match source {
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
                    // The aura checks whether it can apply before including its
                    // own animated form in the same set of affected minions.
                    let sites = geometry::squares(aura.sq_mask)
                        .filter(|&sq| self.sites[usize::from(sq)].is_some())
                        .fold(0, |sites, sq| sites | bit(sq));
                    self.silence_units(|state, target| {
                        geometry::locations(state, target)
                            .any(|at| at.region != Region::Void && sites & bit(at.sq) != 0)
                    });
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
        let outside = self.units.iter().enumerate().fold(0u64, |mask, (slot, unit)| {
            let stopped = self.disabled_from_outside(unit) || self.root_spider_disables(unit, None);
            mask | u64::from(stopped) << slot
        });
        let disabled = outside | crate::resting::disabled_slots(self, outside, Some(silencer.passive_order()));
        self.unit_index(silencer.id).is_some_and(|slot| disabled & (1 << slot) != 0)
    }

    /// Disables that don't come from a rest watcher, a Root Spider or the
    /// unit's own keywords.
    fn disabled_from_outside(&self, unit: &Unit) -> bool {
        !unit.is_avatar
            && (crate::catalog::sites_auras::aura_disables_unit(self, unit)
                || (crate::catalog::site_modifiers::unit_disabled_by_site(self, unit)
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

    fn root_spider_disables(&self, source: &Unit, before: Option<u16>) -> bool {
        self.units.iter().any(|spider| {
            burrowed_root_spider(spider)
                && !spider.silenced
                && !spider.independently_disabled()
                && before.is_none_or(|order| spider.passive_order() < order)
                && geometry::occupies(self, source, Loc { sq: spider.sq, region: Region::Surface })
        })
    }

    fn silence_units(&mut self, affects: impl Fn(&Self, &Unit) -> bool) {
        for slot in 0..self.units.len() {
            let target = &self.units[slot];
            if !target.is_avatar
                && !target.silenced
                && !target.suppress_disables
                && !self.unit_cannot_be_modified(target)
                && affects(self, target)
            {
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

    /// Dates an effect that begins now. It takes a realm id of its own, so every
    /// card and effect already here is older, and every later one is newer.
    pub(crate) fn date_effect(&mut self) -> u16 {
        if self.next_id == 0 { u16::MAX } else { self.alloc_id() }
    }

    /// Units that Infiltrate, Betrayal, Puppet Master or Love Potion took, with
    /// their controller and when that began.
    fn taken_units(&self) -> SmallVec<[(usize, PlayerId, u16); 4]> {
        let slot = |(id, controller, began)| Some((self.unit_index(id)?, controller, began));
        crate::catalog::identity_control::held_puppets(self)
            .chain(self.equipment_rules.love_potion_controls.iter().map(|&(id, _, player, _, began)| (id, player, began)))
            .chain(self.immediate_magic.control_while_stealthed.iter().map(|&(id, player, _, began)| (id, player, began)))
            .filter_map(slot)
            .chain(self.units.iter().enumerate().filter_map(|(index, unit)| {
                unit.temp_control.map(|(player, _, began)| (index, player, began))
            }))
            .collect()
    }

    fn refresh_control(&mut self, sources: &[(usize, Option<Selector>)], taken: &[(usize, PlayerId, u16)]) {
        // Sort grants by entry time. A direct grant on a control source is
        // independent of that source, so apply it before reading its controller.
        // Competing Kings depend on one another and retain timestamp order.
        let mut effects = SmallVec::<[(u32, usize, u16, ControlEffect); 4]>::new();
        let mut direct: SmallVec<[(usize, PlayerId, u16); 4]> = taken.iter().copied().collect();
        let mut previous = None;
        for &(index, selector) in sources {
            let unit = &self.units[index];
            if let Some(selector) = selector && !unit.silenced && !unit.is_disabled() {
                effects.push((u32::from(unit.passive_order()) * 2, index, 0, ControlEffect::Others(selector)));
            }
            // Multiple clauses on one source share a single direct grant.
            if previous != Some(index) && let Some((controller, after)) = unit.mesmerism {
                direct.push((index, controller, after));
            }
            previous = Some(index);
        }
        let grants = effects.len();
        for (index, controller, after) in direct {
            let source = effects[..grants].iter().find(|effect| effect.1 == index).map(|effect| effect.0);
            let time = u32::from(after) * 2 + 1;
            let time = source.map_or(time, |entry| time.min(entry.saturating_sub(1)));
            effects.push((time, index, after, ControlEffect::This(controller)));
        }
        // Grants held back to just before a source on the same unit keep their own order.
        effects.sort_by_key(|&(time, index, after, _)| (time, index, after));
        for (_, index, _, effect) in effects {
            match effect {
                ControlEffect::Others(selector) => self.apply_control_grant(index, selector, None),
                ControlEffect::This(controller) => self.set_control(index, controller),
            }
        }
    }

    fn apply_control_grant(&mut self, source: usize, selector: Selector, limit: Option<i16>) {
        let controller = self.units[source].controller;
        for i in 0..self.units.len() {
            let unit = &self.units[i];
            if unit.controller == controller || !selector.matches(self, &self.units[source], unit) {
                continue;
            }
            if let Some(limit) = limit {
                if !self.unit_cannot_be_modified(unit) && self.unit_power(unit) <= limit {
                    self.units[i].apply_conditional_control(controller);
                }
            } else {
                self.set_control(i, controller);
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
        let mut affinity = crate::catalog::sites_auras::site_affinity_override(
            self,
            s,
            s.affinity(),
            silenced,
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
        let printed = if unit.silenced {
            0
        } else {
            crate::abilities_layer::passives(self, unit).iter().map(|card| card.def().movement).sum()
        };
        let base = 1u8.saturating_add(printed);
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
                    && source.card.grounds_other_minions()
                    && !source.silenced
                    && !source.is_disabled()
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
        }) || self.artifacts.iter().any(|source| {
            matches!(charge_rule(source.card), Some(ChargeRule::NearbyMinions))
                && !self.artifact_silenced_by_acid_rain(source)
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
        matches!(
            crate::generated_cards::position_power_rule(unit.card),
            Some(PositionPower::AtopTower(_))
        ) && !unit.silenced
            && !self.unit_cannot_be_modified(unit)
            && self.occupies_tower_surface(unit)
    }

    fn granted_keywords(&self, unit: &Unit) -> Keywords {
        if self.unit_cannot_be_modified(unit) {
            return if unit.card.resists_modification() {
                unit.printed_keywords()
            } else {
                Keywords::default()
            };
        }
        let mut kw = bound_keywords(unit);
        if super::animation::form(self, unit.id).is_some() {
            kw.0 |= Keywords::AUTOMATON;
        }
        if unit.card.animates_as_flying_automaton() && !unit.silenced {
            kw.0 |= Keywords::AIRBORNE | Keywords::AUTOMATON;
        }
        if self.has_tower_abilities(unit)
            || crate::catalog::sites_auras::site_grants_spellcaster(self, unit)
            || crate::catalog::artifacts_avatars::mix_grants_spellcaster(self, unit)
            || crate::catalog::equipment_rules::bearer_grants_spellcaster(self, unit)
            || unit.card.innate_spellcaster()
        {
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
        if unit.ward && matches!(ward_benefit(unit), Some(WardBenefit::AirborneAndPower(_))) {
            kw.0 |= Keywords::AIRBORNE;
        }
        kw
    }

    pub(crate) fn spell_prohibited(&self, spell: CardId) -> bool {
        self.prohibited_spells.iter().any(|&(_, id)| id == spell)
    }

    pub(crate) fn permits_cast(&self, unit: &Unit, spell: CardId) -> bool {
        if self.spell_prohibited(spell) { return false; }
        // Tabula Rasa silences a minion that bears it. An Avatar can't be silenced and still casts.
        if !unit.is_avatar && self.bears_active(unit, crate::cards::CardId::locks_bearer_modifiers) {
            return false;
        }
        if crate::catalog::collection_access::collection_grant(self, unit.id, Some(spell)) {
            return true;
        }
        let native = unit.is_avatar
            || bound_keywords(unit).has(Keywords::SPELLCASTER)
            || unit.card.innate_spellcaster()
            || self.has_tower_abilities(unit)
            || (!self.unit_cannot_be_modified(unit)
                && (crate::catalog::sites_auras::site_grants_spellcaster(self, unit)
                    || crate::catalog::artifacts_avatars::mix_grants_spellcaster(self, unit)
                    || crate::catalog::equipment_rules::bearer_grants_spellcaster(self, unit)));
        // Vivien the Enchantress has a printed "Spellcaster" from another minion (her FAQ).
        let borrowed = crate::abilities_layer::may_borrow(self, unit)
            && crate::abilities_layer::granted(self, unit).into_iter().any(|card| {
                card.def().keywords.has(Keywords::SPELLCASTER) && card.permits_spell(spell)
            });
        (native && unit.card.permits_spell(spell))
            || borrowed
            || (!self.unit_cannot_be_modified(unit)
                && self.active_bearer_artifacts(unit).any(|artifact| {
                    artifact.card
                        .elemental_bearer_spellcaster()
                        .is_some_and(|element| spell.def().thresholds.requires(element))
                }))
    }

    fn refresh_disables(&mut self, bound: &[usize]) {
        let has_bound_keywords =
            |unit: &Unit| bound_keywords(unit).has(Keywords::WATERBOUND | Keywords::LANDBOUND);
        if !self.units.iter().any(|unit| {
            unit.location_disabled
                || matches!(unit.card.interaction(),Some(crate::generated_rule_permissions::Interaction::RestingDisable{..}))
                || has_bound_keywords(unit)
                || burrowed_root_spider(unit)
                || unit.card.requires_adjacent_spellcaster()
                || crate::catalog::sites_auras::aura_disables_unit(self, unit)
                || crate::catalog::site_modifiers::unit_disabled_by_site(self, unit)
                || unit.card.requires_disable_check()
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
                burrowed_root_spider(unit)
                    && !unit.silenced
                    && !unit.independently_disabled()
                    && !terrain.is_some_and(|terrain| bound_disabled(unit, terrain))
            })
            .fold(0, |squares, spider| squares | bit(spider.sq));
        let mut disabled = self
            .units
            .iter()
            .enumerate()
            .fold(0u64, |mask, (index, unit)| {
                let in_disabled_location = !unit.is_avatar
                    && (terrain.is_some_and(|terrain| bound_disabled(unit, terrain))
                        || (unit.region == Region::Surface
                            && spider_squares & geometry::occupied_squares(unit) != 0))
                    && !self.unit_cannot_be_modified(unit)
                    && !crate::catalog::artifacts_avatars::cannot_be_disabled(unit);
                if in_disabled_location || self.disabled_from_outside(unit) {
                    mask | (1 << index)
                } else {
                    mask
                }
            });
        disabled |= crate::resting::disabled_slots(self, disabled, None);
        // Ignore the previous derived flag, but respect independent disables.
        for &index in bound {
            let spirit = &self.units[index];
            if spirit.silenced || self.unit_cannot_be_modified(spirit) {
                continue;
            }
            if !self.units.iter().enumerate().any(|(slot, ally)| {
                ally.controller == spirit.controller
                    && geometry::in_proximity(self, spirit, ally, false)
                    && disabled & (1 << slot) == 0
                    && !ally.independently_disabled()
                    && ((!ally.silenced && ally.is_avatar)
                        || self.granted_keywords(ally).has(Keywords::SPELLCASTER))
            }) {
                disabled |= 1 << index;
            }
        }
        for (index, unit) in self.units.iter_mut().enumerate() {
            unit.location_disabled = disabled & (1 << index) != 0;
            if unit.location_disabled {
                unit.ward = false;
                unit.stealth = false;
            }
        }
    }

    pub(crate) fn unit_cannot_be_modified(&self, unit: &Unit) -> bool {
        unit.card.resists_modification() || self.bears_active(unit, crate::cards::CardId::locks_bearer_modifiers)
    }

    #[inline]
    pub fn unit_keywords(&self, u: &Unit) -> Keywords {
        self.keywords_with(u, None)
    }

    fn keywords_with(&self, u: &Unit, board: Option<&BoardEvaluation<'_>>) -> Keywords {
        let burrowing = |unit: &Unit| crate::casting::minion::granted_burrowing(
            self, unit, board.map(|view| (view.terrain.all_minions_burrow, view.digging)),
        );
        if u.is_disabled() {
            return Keywords::default();
        }
        let mut kw = self.granted_keywords(u);
        kw.0 |= crate::abilities_layer::granted_keywords(self, u);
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
        if self.bears_active(u, |card| crate::generated_cards::immobile_below(card).is_some_and(|limit| self.unit_power(u) < limit)) {
            kw.0 |= Keywords::IMMOBILE;
        }
        if u.burrowed_safely && u.region == Region::Underground {
            kw.0 |= Keywords::BURROWING | Keywords::IMMOBILE;
        }
        if burrowing(u) {
            kw.0 |= Keywords::BURROWING;
        }
        if crate::catalog::special_actions::temporary_voidwalk(self, u) {
            kw.0 |= Keywords::VOIDWALK;
        }
        kw.0 |= crate::catalog::site_modifiers::site_granted_keywords(self, u, board.map(|view| view.hellmouth)).0;
        let mut carried_by = u.carried_by;
        while let Some(index) = carried_by.and_then(|id| self.unit_index(id)) {
            let carrier = &self.units[index];
            if carrier.is_disabled() {
                break;
            }
            const MOVEMENT: u32 =
                Keywords::AIRBORNE | Keywords::BURROWING | Keywords::SUBMERGE | Keywords::VOIDWALK;
            let mut inherited = self.granted_keywords(carrier);
            if !self.unit_cannot_be_modified(carrier)
                && burrowing(carrier)
            {
                inherited.0 |= Keywords::BURROWING;
            }
            self.apply_keyword_losses(carrier, &mut inherited);
            kw.0 |= inherited.0 & MOVEMENT;
            carried_by = carrier.carried_by;
        }
        self.apply_keyword_losses(u, &mut kw);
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
        if crate::catalog::minion_combat::gossamer_ghost_active(u) {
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
        if unit.silenced || unit.is_disabled() {
            return 0;
        }
        let count = crate::abilities_layer::passives(self, unit).into_iter().map(|card| match named_power(card) {
            Some(NamedPower::Nearby { name, .. }) => self
                .units
                .iter()
                .filter(|other| {
                    other.id != unit.id
                        && (other.card == name
                            || (!other.silenced
                                && !other.is_disabled()
                                && matches!(
                                    named_power(other.card),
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
        if unit.silenced || unit.is_disabled() {
            return 0;
        }
        let controller = unit.before_conditional_control();
        let rules = crate::abilities_layer::passives(self, unit).into_iter()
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
        if unit.is_disabled() || unit.silenced {
            return 0;
        }
        let occupied = geometry::occupied_squares(unit);
        let rules = crate::abilities_layer::passives(self, unit).into_iter()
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
                connected_sites(sites, occupied, terrain.wrap).count_ones()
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
        let artifact_grants = self.artifacts.iter().filter(|artifact| {
            let Some(rule) = static_power_rule(artifact.card) else {
                return false;
            };
            if self.artifact_silenced_by_acid_rain(artifact) {
                return false;
            }
            let bearer = artifact.carried_by.and_then(|id| self.unit_index(id))
                .map(|slot| &self.units[slot]);
            match rule {
                UncontestedNearbyAllies => {
                    let owner = bearer.map(Unit::before_conditional_control)
                        .or_else(|| artifact.card.def().is_monument.then_some(artifact.controller));
                    let at = Loc { sq: artifact.sq, region: artifact.region };
                    owner == Some(controller)
                        && geometry::overlaps_area(self, unit, at, nearby_mask(at.sq, self.edges_connected()))
                        && !self.units.iter().any(|enemy| {
                            enemy.before_conditional_control() != controller
                                && geometry::occupies(self, enemy, at)
                        })
                }
                NearbyOrdinaryAlliesOfOrdinaryBearer => {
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
                    && self.treats_as_evil(unit, site.controller)
                    && !site.is_rubble
                    && !self.site_is_silenced(site.sq)
                    && !crate::courts::site_is_disabled(self, &site)
            })
        }).count();

        i16::try_from(artifact_grants + site_grants).unwrap_or(i16::MAX)
    }

    fn ward_power(&self, unit: &Unit) -> i16 {
        match ward_benefit(unit) {
            Some(WardBenefit::RealmPower(amount)) => {
                let unit_wards = self.units.iter().filter(|warded| warded.ward).count();
                let site_wards = self.sites.iter().flatten().filter(|site| site.ward).count();
                amount.saturating_mul((unit_wards + site_wards) as i16)
            }
            Some(WardBenefit::AirborneAndPower(amount)) => amount * i16::from(unit.ward),
            None => 0,
        }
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
                for (selector, amount) in active_grants(source) {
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

    pub(crate) fn expire_end_effects(&mut self) {
        crate::catalog::minion_drags::expire_end(self);
        self.warps.clear();
        self.destination_cast_grants.clear();
        self.site_modifiers.expire_end();
        self.immediate_magic.expire_end();
        self.equipment_rules.expire_end();
        self.site_triggers.expire_end();
        self.collection_access.expire_end();
        self.zone_choices.expire_end();
        // Clear damage before expiring power bonuses or resolving after-turn hooks.
        for site in self.sites.iter_mut().flatten() {
            site.temporary_affinity = Thresholds::default();
            site.temporary_flood_at = None;
            site.floodplain_used = false;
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
            if let Some((_, prev_ctrl, _)) = unit.temp_control.take() {
                unit.set_base_control(prev_ctrl);
                returned = true;
            }
            unit.mutation = None;
            unit.suppress_disables = false;
            unit.turn_actions = 0;
        }
        if returned {
            self.refresh_ongoing_effects();
        }
    }

    pub(crate) fn expire_start_effects(&mut self, player: PlayerId) {
        self.expire_redirects(player);
        crate::ecs::forms::expire(self, player);
        if self.site_modifiers.expire_start(player)
            && let Some(avatar) = self.avatar_of_mut(player)
            && avatar.life > 0
        {
            avatar.deaths_door = false;
            avatar.door_turn = 0;
        }
        self.immediate_magic.expire_start(player);
        let permafrost = crate::catalog::site_triggers::permafrost_mask(self);
        self.equipment_rules.expire_start(&mut self.realm.units, player, permafrost);
        self.nearby_protection.retain(|protection| protection.controller != player);
        self.witch_curses.begin_turn(player);
        crate::courts::expire(self, player);
        for unit in &mut self.units {
            if let Some(mask) = unit.disable_until_start
                && !crate::catalog::site_triggers::holds_disable_in(permafrost, unit)
            {
                let remaining = mask & !(1 << player);
                unit.disable_until_start = (remaining != 0).then_some(remaining);
            }
            if let Some(mask) = unit.airborne_until_start {
                unit.airborne_until_start = std::num::NonZeroU8::new(mask.get() & !(1 << player));
            }
            if let Some(mask) = unit.shrink_until {
                let remaining = mask & !(1 << player);
                unit.shrink_until = (remaining != 0).then_some(remaining);
            }
        }
        self.refresh_ongoing_effects();
    }
}
