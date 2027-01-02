use crate::cards::{CardId, CardType, Elements};
use crate::damage::modify::Origin;
use crate::damage::redirect::Hit;
use crate::ecs::geometry;
use crate::effects::{consume_ward, replace_fire_damage};
use crate::generated_cards::{DEMON_MINION_TYPE, FAERIE_MINION_TYPE, MINION_TYPES, SPIRIT_MINION_TYPE, UNDEAD_MINION_TYPE};
use crate::engine::PreparedStrike;
use crate::grid::{Loc, nearby_mask};
use crate::state::{GameState, PerArtifact, PerUnit, PlayerId, Unit};
use smallvec::SmallVec;

#[path = "../generated/damage_prevention.rs"]
mod printed;

use printed::{PrintedPrevention, UnitDamageFilter};

pub(crate) fn fire_replacement(card: CardId) -> Option<i8> {
    printed::fire_to_turn_power(card)
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct UnitSource {
    id: u16,
    ranged: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    element: Option<crate::cards::Element>,
}

impl UnitSource {
    pub(crate) fn id(self) -> u16 {
        self.id
    }

    pub(crate) fn new(id: u16, ranged: bool) -> Self {
        Self { id, ranged, element: None }
    }

    pub(crate) fn ability(id: u16, element: Option<crate::cards::Element>) -> Self {
        Self { id, ranged: false, element }
    }

    pub(crate) fn finish_damage(self, state: &mut GameState) {
        if let Some(index) = state.unit_index(self.id) {
            state.units[index].interact();
        }
    }

    /// The unit whose ability deals the damage has Lethal.
    pub(crate) fn is_lethal(self, state: &GameState) -> bool {
        state.unit_index(self.id)
            .is_some_and(|index| state.unit_keywords(&state.units[index]).has(crate::cards::Keywords::LETHAL))
    }
}

struct UnitTraits {
    power: i16,
    minion_types: u32,
    ranged: bool,
}

impl UnitTraits {
    fn find(state: &GameState, card: CardId, unit: Option<UnitSource>) -> Self {
        let ranged = unit.is_some_and(|source| source.ranged);
        if let Some(index) = unit.and_then(|source| state.unit_index(source.id)) {
            let unit = &state.units[index];
            return Self {
                power: state.unit_power(unit),
                minion_types: if unit.is_avatar { 0 } else { state.effective_minion_types(unit) },
                ranged,
            };
        }
        let def = card.def();
        let power = (i16::from(def.attack.unwrap_or(0)) + i16::from(def.defence.unwrap_or(1))) / 2;
        Self {
            power,
            minion_types: if def.cast_type() == CardType::Minion { MINION_TYPES[usize::from(card.0)] } else { 0 },
            ranged,
        }
    }

    fn matches(&self, filter: UnitDamageFilter) -> bool {
        match filter {
            UnitDamageFilter::Tribes => self.minion_types & (DEMON_MINION_TYPE | SPIRIT_MINION_TYPE | UNDEAD_MINION_TYPE) != 0,
            UnitDamageFilter::PowerAtLeast(n) => self.power >= n,
            UnitDamageFilter::RangedStrike => self.ranged,
        }
    }
}

fn active_printed_prevention(state: &GameState, unit: &Unit) -> SmallVec<[PrintedPrevention; 2]> {
    if unit.silenced || unit.is_disabled() {
        return SmallVec::new();
    }
    crate::abilities_layer::passives(state, unit).into_iter().filter_map(printed::printed_prevention).collect()
}

/// Evaluate Lethal at the recipient after replacement and prevention.
pub(crate) fn is_lethal(state: &GameState, target: &Unit, inherent: bool) -> bool {
    if target.is_avatar {
        return false;
    }
    let lethal = inherent
        || state.artifact_sources().any(|artifact| {
            printed::grants_lethal_nearby(artifact.card)
                && !state.artifact_silenced_by_acid_rain(&artifact)
                && geometry::overlaps_area(
                    state,
                    target,
                    Loc {
                        sq: artifact.sq,
                        region: artifact.region,
                    },
                    nearby_mask(artifact.sq, state.edges_connected()),
                )
        });
    lethal
        && !state.units.iter().any(|unit| {
            printed::protects_nearby_from_lethal(unit.card)
                && !unit.silenced
                && !unit.is_disabled()
                && unit.controller == target.controller
                && geometry::in_proximity(state, unit, target, true)
        })
}

#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct DamageAmount {
    incoming: i16,
    after_active: i16,
    pub(crate) reduced: i16,
    immunities: u8,
    /// How often the unit takes damage here. Separate damage can land at the same moment.
    times: u8,
    pub(crate) redirected: bool,
    pub(crate) draw_on_death: bool,
    pub(crate) lethal: bool,
}

impl DamageAmount {
    pub(crate) fn times(self) -> u8 {
        self.times
    }

    /// The damage before prevention.
    pub(crate) fn incoming(self) -> i16 {
        self.incoming
    }

    pub(crate) fn add(&mut self, other: Self) {
        self.incoming = self.incoming.saturating_add(other.incoming);
        self.after_active = self.after_active.saturating_add(other.after_active);
        self.reduced = self.reduced.saturating_add(other.reduced);
        self.immunities |= other.immunities;
        self.times = self.times.saturating_add(other.times);
        self.redirected |= other.redirected;
        self.draw_on_death |= other.draw_on_death;
        self.lethal |= other.lethal;
    }
}

/// Capacity is bounded by the number of distinct artifacts in the realm.
struct Barrier {
    player: PlayerId,
    unit_id: u16,
    remaining: i16,
    // Oldest first. Only copies covering every hit can take its place.
    copies: SmallVec<[u16; 2]>,
}

#[derive(Default)]
pub(crate) struct DamageGroup {
    barriers: SmallVec<[Barrier; 2]>,
}

impl DamageGroup {
    fn absorb(&mut self, state: &GameState, target: &Unit, amount: i16) -> bool {
        let mut copies = SmallVec::<[u16; 2]>::new();
        let mut threshold = 0;
        for (id, break_at) in crate::catalog::equipment_rules::allied_damage_barrier(state, target) {
            if copies.is_empty() || id < copies[0] {
                threshold = break_at;
                copies.insert(0, id);
            } else {
                copies.push(id);
            }
        }
        let Some(&oldest) = copies.first() else { return false };
        if let Some(row) = self.barriers.iter_mut().find(|row| row.copies[0] == oldest) {
            row.remaining = row.remaining.saturating_sub(amount);
            row.copies.retain(|id| copies.contains(id));
        } else {
            self.barriers.push(Barrier {
                player: target.controller,
                unit_id: target.id,
                remaining: threshold.saturating_sub(amount),
                copies,
            });
        }
        true
    }

    pub(crate) fn finish(self, state: &mut GameState) {
        for row in self.barriers {
            if row.remaining <= 0 {
                crate::catalog::equipment_rules::break_damage_barrier(state, row.copies[0]);
            }
        }
    }

    pub(crate) fn finish_with_choices(mut self, state: &mut GameState) -> SmallVec<[Impact; 2]> {
        self.barriers.retain(|row| row.remaining <= 0);
        // Each breaking group needs its own copy. Keep the original break
        // order when no group has a spare.
        let reserved: PerArtifact<_> = self.barriers.iter().map(|row| row.copies[0]).collect();
        let mut choose = [false; 2];
        for row in &self.barriers {
            if row.copies.iter().any(|id| !reserved.contains(id)) {
                choose[usize::from(row.player)] = true;
            }
        }
        let mut choices = SmallVec::new();
        for row in self.barriers {
            if !choose[usize::from(row.player)] && !choose[usize::from(state.active_player)] {
                crate::catalog::equipment_rules::break_damage_barrier(state, row.copies[0]);
                continue;
            }
            choices.push(Impact {
                unit_id: row.unit_id, amount: 0, times: 1, redirected: false, draw_on_death: false, lethal: false,
                prevention: Some(PreventionChoice {
                    player: row.player, unit_id: row.unit_id, effects: 0, helmets: 0,
                    barriers: row.copies.into_vec(),
                }),
            });
        }
        choices
    }
}

pub(crate) fn prepare_effect_contribution(
    state: &mut GameState,
    index: usize,
    source: Option<CardId>,
    amount: i16,
    unit_source: Option<UnitSource>,
) -> Option<Impact> {
    let mut group = DamageGroup::default();
    let mut hit = Hit::direct(state.units[index].id, amount);
    hit.settle(state, Origin::effect(unit_source.map(UnitSource::id)));
    let packet = prepare_effect_in_group(state, index, source, hit.amount, unit_source, &mut group);
    group.finish_with_choices(state).pop().or_else(|| Impact::new(state, hit.recipient, packet))
}

/// Whether an effect's damage reaches this unit in full with nothing for a player to choose.
pub(crate) fn lands_in_full(state: &mut GameState, index: usize, source: CardId, amount: i16) -> bool {
    let id = state.units[index].id;
    if crate::damage::redirect::may_replace(state, id, amount) {
        return false;
    }
    let mut group = DamageGroup::default();
    let packet = prepare_contribution_from(state, index, Some(source), amount, None, &mut group);
    group.barriers.is_empty() && packet.reduced == amount
        && Impact::new(state, id, packet).is_some_and(|impact| impact.prevention.is_none())
}

/// Prevent one settled non-strike packet at its final recipient before combining hits.
pub(crate) fn prepare_effect_in_group(
    state: &mut GameState,
    index: usize,
    source: Option<CardId>,
    amount: i16,
    unit_source: Option<UnitSource>,
    group: &mut DamageGroup,
) -> DamageAmount {
    prepare_contribution_from(state, index, source, amount, unit_source, group)
}

pub(crate) fn prepare_strike_in_group(
    state: &mut GameState,
    index: usize,
    source: CardId,
    amount: i16,
    unit_source: Option<UnitSource>,
    group: &mut DamageGroup,
) -> DamageAmount {
    prepare_contribution_from(state, index, Some(source), amount, unit_source, group)
}

/// Apply ongoing prevention after every modifier. Keep this private
/// so callers must choose whether they are resolving a strike or an effect.
fn prepare_contribution_from(
    state: &mut GameState,
    index: usize,
    source: Option<CardId>,
    amount: i16,
    unit_source: Option<UnitSource>,
    group: &mut DamageGroup,
) -> DamageAmount {
    if amount <= 0 {
        return DamageAmount::default();
    }
    let target = state.units[index];
    let source_type = source.map(|card| card.def().card_type);
    if source.is_some_and(|card| target.protected_from_card(state, card))
        || (source_type == Some(CardType::Site) && state.unit_ignores_site_abilities(&target))
    {
        return DamageAmount::default();
    }
    let magic = unit_source.is_none() && source_type == Some(CardType::Magic);
    let non_unit = unit_source.is_none()
        && matches!(source_type, Some(CardType::Magic | CardType::Artifact | CardType::Aura | CardType::Site));
    if non_unit && state.unit_protected_from_non_unit(&target) {
        return DamageAmount::default();
    }
    if crate::catalog::equipment_rules::is_encased_in_ice(state, target.id) {
        return DamageAmount::default();
    }
    if group.absorb(state, &target, amount) {
        return DamageAmount::default();
    }
    let fire = match unit_source.and_then(|source| source.element) {
        Some(element) => element == crate::cards::Element::Fire,
        None => source.is_some_and(|card| card.def().elements.0 & Elements::FIRE != 0),
    };
    if fire && replace_fire_damage(&mut state.units[index]) {
        return DamageAmount::default();
    }
    if magic && state.unit_has_magic_protection(&target) {
        return DamageAmount::default();
    }
    let unit_card = source.filter(|card| unit_source.is_some()
        || matches!(card.def().cast_type(), CardType::Avatar | CardType::Minion));
    let mut traits = None;
    let mut source_matches = |filter| unit_card.is_some_and(|card| {
        traits.get_or_insert_with(|| UnitTraits::find(state, card, unit_source)).matches(filter)
    });
    let mut immunities = 0;
    for artifact in state.realm.equipment_of(target.id) {
        let immune = (printed::bearer_immune_with_all_elements(artifact.card)
            && state.unit_elements(&target).0.count_ones() == 4)
            || (!target.is_avatar && printed::bearer_immunity_threshold(artifact.card)
                .is_some_and(|n| source_matches(UnitDamageFilter::PowerAtLeast(n))));
        if immune && state.artifacts_modify(&target) && !state.artifact_silenced_by_acid_rain(artifact) {
            immunities |= 1 << state.artifact_controller(artifact).unwrap_or(artifact.owner);
        }
    }
    let intrinsic = active_printed_prevention(state, &target);
    let immune = intrinsic.iter().any(|&rule| match rule {
        PrintedPrevention::ImmuneToDeserts => {
            source.is_some_and(crate::generated_cards::is_desert_site)
        }
        PrintedPrevention::ImmuneToFireMagic => magic && fire,
        PrintedPrevention::ImmuneToFireDamage => fire,
        PrintedPrevention::ImmuneToUnits(filter) => source_matches(filter),
        _ => false,
    });
    if immune {
        immunities |= 1 << target.controller;
    }
    let intrinsic = intrinsic.iter().fold(0, |sum, rule| match rule {
        PrintedPrevention::Reduce(amount) => sum + amount,
        _ => sum,
    });
    let mut reduction = 0;
    for unit in &state.units {
        for rule in active_printed_prevention(state, unit) { match rule {
            PrintedPrevention::NearbyImmuneToMagic
                if magic && geometry::in_proximity(state, &target, unit, true) =>
            {
                immunities |= 1 << unit.controller;
            }
            PrintedPrevention::NearbyAlliesImmuneToUnits { source, faeries_only }
                if unit.controller == target.controller
                    && (!faeries_only || (!target.is_avatar && state.effective_minion_types(&target) & FAERIE_MINION_TYPE != 0))
                    && geometry::in_proximity(state, &target, unit, true)
                    && source_matches(source) =>
            {
                immunities |= 1 << unit.controller;
            }
            PrintedPrevention::ReduceNearbyAllied(amount)
                if unit.controller == target.controller
                    && geometry::in_proximity(state, &target, unit, true) =>
            {
                reduction += amount;
            }
            _ => {}
        } }
    }
    let per_ally = state.immediate_magic.prevention_per_ally[usize::from(target.controller)];
    if per_ally > 0 {
        for unit in &state.units {
            if unit.id != target.id
                && unit.controller == target.controller
                && geometry::in_proximity(state, &target, unit, true)
            {
                reduction = reduction.saturating_add(i16::from(per_ally));
            }
        }
    }
    let remaining_after = |player: PlayerId, amount: i16| {
        if immunities & (1 << player) != 0 {
            0
        } else if player == target.controller {
            (amount - reduction - intrinsic).max(0)
        } else {
            amount
        }
    };
    let after_active = remaining_after(state.active_player, amount);
    let reduced = remaining_after(1 - state.active_player, after_active);
    DamageAmount {
        incoming: amount,
        after_active,
        reduced,
        immunities,
        times: u8::from(reduced > 0),
        ..DamageAmount::default()
    }
}

/// Spend at most one prevention use for a simultaneous batch on this recipient.
pub(crate) fn prevents_batch(state: &mut GameState, index: usize) -> bool {
    let unit = &state.units[index];
    if ready_bearer(state, unit).is_some() {
        DamagePrevention::Spend(PreventionKind::Bearer).apply(state, index);
    } else if printed_ready(state, unit) {
        DamagePrevention::Spend(PreventionKind::Printed).apply(state, index);
    } else {
        return consume_ward(&mut state.units[index]);
    }
    true
}

/// Separate once-per-turn pools attached to the recipient. Spending a use
/// remains effective through equipment transfers and form changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum PreventionKind {
    /// Supplied by an ability of the unit.
    Printed,
    /// Supplied by equipment carried by the unit.
    Bearer,
}

/// Outcomes available when ordering a recipient's damage prevention.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum DamagePrevention {
    Spend(PreventionKind),
    Ward,
    Reduction,
    /// Return this physical artifact to its owner's hand.
    ReturnArtifact { artifact_id: u16 },
    Immunity,
    /// Choose which allied barrier prevents this group and breaks.
    BreakBarrier { artifact_id: u16 },
}

impl DamagePrevention {
    const ALL: [Self; 5] = [
        Self::Spend(PreventionKind::Bearer),
        Self::Spend(PreventionKind::Printed),
        Self::Ward,
        Self::Reduction,
        Self::Immunity,
    ];

    fn bit(self) -> u8 {
        match self {
            Self::Spend(PreventionKind::Bearer) => 1,
            Self::Spend(PreventionKind::Printed) => 2,
            Self::Ward => 4,
            Self::Reduction => 8,
            Self::Immunity => 16,
            Self::ReturnArtifact { .. } | Self::BreakBarrier { .. } => 0,
        }
    }

    pub(crate) fn apply(self, state: &mut GameState, index: usize) {
        let id = state.units[index].id;
        match self {
            Self::Spend(kind) => state.realm.spend_prevention(id, kind, state.turn),
            Self::Ward => state.units[index].ward = false,
            Self::Reduction | Self::Immunity => {}
            Self::BreakBarrier { artifact_id } => {
                crate::catalog::equipment_rules::break_damage_barrier(state, artifact_id);
            }
            Self::ReturnArtifact { artifact_id } => {
                use crate::ecs::lifecycle::{
                    ArtifactDestination, ArtifactOrder, remove_artifact_at,
                };

                let slot = state
                    .artifacts
                    .iter()
                    .position(|artifact| artifact.id == artifact_id)
                    .expect("live prevention equipment");
                remove_artifact_at(
                    state,
                    slot,
                    ArtifactDestination::Hand,
                    ArtifactOrder::KeepOrder,
                )
                .expect("equipment prevention must return the artifact");
            }
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct PreventionChoice {
    pub(crate) player: PlayerId,
    pub(crate) unit_id: u16,
    effects: u8,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "is_zero"))]
    helmets: u8,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    barriers: Vec<u16>,
}

#[cfg(feature = "serde")]
fn is_zero(count: &u8) -> bool {
    *count == 0
}

impl PreventionChoice {
    pub(crate) fn effects<'a>(&'a self, state: &'a GameState) -> impl Iterator<Item = DamagePrevention> + 'a {
        DamagePrevention::ALL
            .into_iter()
            .filter(move |effect| {
                if self.effects & effect.bit() == 0 {
                    return false;
                }
                let Some(index) = state.unit_index(self.unit_id) else { return false };
                let unit = &state.units[index];
                match effect {
                    DamagePrevention::Spend(PreventionKind::Bearer) => ready_bearer(state, unit) == Some(self.player),
                    DamagePrevention::Spend(PreventionKind::Printed) => unit.controller == self.player && printed_ready(state, unit),
                    DamagePrevention::Ward => unit.controller == self.player && unit.ward && !unit.is_disabled(),
                    _ => true,
                }
            })
            .chain(
                (self.helmets != 0)
                    .then(|| returnable_artifacts(state, self.unit_id))
                    .into_iter()
                    .flatten()
                    .map(|artifact_id| DamagePrevention::ReturnArtifact { artifact_id }),
            )
            .chain(
                self.barriers.iter().copied()
                    .map(|artifact_id| DamagePrevention::BreakBarrier { artifact_id }),
            )
    }
}

fn returnable_artifacts(state: &GameState, unit_id: u16) -> impl Iterator<Item = u16> + '_ {
    state.active_equipment(unit_id)
        .filter(|artifact| printed::returns_to_prevent_strike(artifact.card))
        .map(|artifact| artifact.id)
}

fn ready_bearer(state: &GameState, unit: &Unit) -> Option<PlayerId> {
    if state.prevention_used(unit.id, PreventionKind::Bearer, state.turn) {
        return None;
    }
    state.borne_artifacts(unit).find_map(|artifact| {
        let threshold = printed::first_damage_above(artifact.card)?;
        (state.unit_power(unit) > threshold).then_some(unit.controller)
    })
}

fn printed_ready(state: &GameState, unit: &Unit) -> bool {
    active_printed_prevention(state, unit).iter().any(|rule| matches!(rule, PrintedPrevention::PreventFirstDamageEachTurn)) && !state.prevention_used(unit.id, PreventionKind::Printed, state.turn)
}

fn prevention(
    state: &GameState,
    unit: &Unit,
    amount: DamageAmount,
    strike: bool,
) -> Option<PreventionChoice> {
    let mut effects = [0; 2];
    if let Some(player) = ready_bearer(state, unit) {
        effects[usize::from(player)] |= DamagePrevention::Spend(PreventionKind::Bearer).bit();
    }
    if printed_ready(state, unit) {
        effects[usize::from(unit.controller)] |= DamagePrevention::Spend(PreventionKind::Printed).bit();
    }
    if unit.ward && !unit.is_disabled() {
        effects[usize::from(unit.controller)] |= DamagePrevention::Ward.bit();
    }
    let helmets = if strike {
        returnable_artifacts(state, unit.id).count() as u8
    } else {
        0
    };
    // Every offered outcome leaves zero damage, so only the first eligible player acts.
    [state.active_player, 1 - state.active_player]
        .into_iter()
        .find_map(|player| {
            let (before, after) = if player == state.active_player {
                (amount.incoming, amount.after_active)
            } else {
                (amount.after_active, amount.reduced)
            };
            if before <= 0 {
                return None;
            }
            let mut effects = effects[usize::from(player)];
            if after <= 0 {
                effects |= if amount.immunities & (1 << player) != 0 {
                    DamagePrevention::Immunity.bit()
                } else {
                    DamagePrevention::Reduction.bit()
                };
            }
            let helmets = if player == unit.controller {
                helmets
            } else {
                0
            };
            (effects != 0 || helmets != 0).then_some(PreventionChoice {
                player,
                unit_id: unit.id,
                effects,
                helmets,
                barriers: Vec::new(),
            })
        })
}

// A straight flight visits at most one row or column.
const MAX_RECIPIENTS: usize = if crate::grid::GRID_W > crate::grid::GRID_H {
    crate::grid::GRID_W
} else {
    crate::grid::GRID_H
};

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Impact {
    pub(crate) unit_id: u16,
    pub(crate) amount: i16,
    /// See `DamageAmount::times`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "once"))]
    pub(crate) times: u8,
    prevention: Option<PreventionChoice>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) redirected: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) draw_on_death: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) lethal: bool,
}

#[cfg(feature = "serde")]
fn once(times: &u8) -> bool {
    *times == 1
}

impl Impact {
    pub(crate) fn new(state: &GameState, unit_id: u16, amount: DamageAmount) -> Option<Self> {
        Self::prepare(state, unit_id, amount, false)
    }

    pub(crate) fn strike(state: &GameState, unit_id: u16, amount: DamageAmount) -> Option<Self> {
        Self::prepare(state, unit_id, amount, true)
    }

    fn prepare(
        state: &GameState,
        unit_id: u16,
        amount: DamageAmount,
        strike: bool,
    ) -> Option<Self> {
        if amount.incoming <= 0 {
            return None;
        }
        let unit = &state.units[state.unit_index(unit_id)?];
        let reduced_to_zero = amount.reduced == 0;
        let prevention = prevention(state, unit, amount, strike);
        if reduced_to_zero
            && prevention.as_ref().is_some_and(|choice| {
                choice.helmets == 0
                    && (choice.effects == DamagePrevention::Reduction.bit()
                        || choice.effects == DamagePrevention::Immunity.bit())
            })
        {
            return None;
        }
        Some(Self {
            unit_id,
            amount: if reduced_to_zero {
                amount.incoming
            } else {
                amount.reduced
            },
            times: amount.times.max(1),
            prevention,
            redirected: amount.redirected,
            draw_on_death: amount.draw_on_death,
            lethal: amount.lethal,
        })
    }
}

pub(crate) fn prevention_choices(
    hits: &[Option<Impact>],
    player: PlayerId,
) -> impl Iterator<Item = PreventionChoice> + '_ {
    let pending = || hits.iter().flatten().filter_map(|hit| hit.prevention.as_ref());
    pending().filter(move |choice| choice.player == player).filter_map(move |choice| {
        let mut offered = choice.clone();
        // Another group's oldest copy becomes available if it picks a spare.
        if let Some(&oldest) = choice.barriers.first() {
            offered.barriers.retain(|id| {
                *id == oldest || !pending().any(|other| other.barriers.first() == Some(id))
            });
        }
        (offered.barriers.len() > 1 || offered.effects.count_ones() + u32::from(offered.helmets) > 1)
            .then_some(offered)
    })
}

pub(crate) fn choose_prevention(
    state: &mut GameState,
    hits: &mut [Option<Impact>],
    id: u16,
    effect: DamagePrevention,
) {
    let hit = hits
        .iter_mut()
        .flatten()
        .find(|hit| hit.unit_id == id)
        .expect("offered prevention recipient");
    if hit.prevention.as_ref().is_some_and(|choice| choice.effects(state).any(|candidate| candidate == effect)) {
        apply_prevention(state, hit, effect);
        if let DamagePrevention::BreakBarrier { artifact_id } = effect {
            for choice in hits.iter_mut().flatten().filter_map(|hit| hit.prevention.as_mut()) {
                choice.barriers.retain(|&id| id != artifact_id);
            }
        }
    }
}

fn apply_prevention(state: &mut GameState, hit: &mut Impact, effect: DamagePrevention) {
    if let Some(index) = state.unit_index(hit.unit_id) {
        effect.apply(state, index);
    }
    hit.amount = 0;
    hit.prevention = None;
}

/// Finish one player's prevention before considering the other player.
pub(crate) fn advance_prevention(
    state: &mut GameState,
    hits: &mut [Option<Impact>],
) -> Option<PlayerId> {
    for player in [state.active_player, 1 - state.active_player] {
        // A previously eligible bearer can have lost its equipment or power.
        // Only defer to the scheduler if there is still a real choice.
        if prevention_choices(hits, player).any(|choice| choice.effects(state).nth(1).is_some()) {
            return Some(player);
        }
        for hit in hits.iter_mut().flatten() {
            if let Some(choice) = hit.prevention.as_ref().filter(|choice| choice.player == player) {
                let live = choice.effects(state).next();
                if let Some(effect) = live {
                    apply_prevention(state, hit, effect);
                } else {
                    hit.prevention = None;
                }
            }
        }
    }
    None
}

/// Storage for the impacts of one batch of damage.
pub(crate) trait Impacts: AsRef<[Option<Impact>]> + AsMut<[Option<Impact>]> + IntoIterator<Item = Option<Impact>> {
    fn collect(impacts: impl Iterator<Item = Option<Impact>>) -> Self;
}

/// The impacts of one straight flight, which stays in place while its projectile waits for a choice.
type FlightImpacts = [Option<Impact>; MAX_RECIPIENTS];

impl Impacts for FlightImpacts {
    fn collect(impacts: impl Iterator<Item = Option<Impact>>) -> Self {
        let mut flight = [const { None }; MAX_RECIPIENTS];
        for (index, impact) in impacts.enumerate() {
            flight[index] = impact;
        }
        flight
    }
}

impl Impacts for PerUnit<Option<Impact>> {
    fn collect(impacts: impl Iterator<Item = Option<Impact>>) -> Self {
        impacts.collect()
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize), serde(bound = "H: Impacts"))]
pub(crate) struct DamageBatch<H = FlightImpacts> {
    chooser: Option<PlayerId>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    ability_source: Option<UnitSource>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    strike: Option<PreparedStrike>,
    #[cfg_attr(feature = "serde", serde(serialize_with = "serialize_impacts"))]
    hits: H,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) lethal_effect: bool,
}

#[cfg(feature = "serde")]
fn serialize_impacts<H: Impacts, S: serde::Serializer>(hits: &H, serializer: S) -> Result<S::Ok, S::Error> {
    serde::Serialize::serialize(hits.as_ref(), serializer)
}

impl<H: Impacts> DamageBatch<H> {
    pub(crate) fn build(
        state: &mut GameState,
        source: CardId,
        hits: impl IntoIterator<Item = Hit>,
        strike: Option<PreparedStrike>,
    ) -> Self {
        Self::build_from(state, source, hits, strike, None)
    }

    pub(crate) fn build_from(
        state: &mut GameState,
        source: CardId,
        hits: impl IntoIterator<Item = Hit>,
        strike: Option<PreparedStrike>,
        unit_source: Option<UnitSource>,
    ) -> Self {
        Self::prepare_hits(state, source, hits, strike, unit_source, strike.is_some())
    }

    /// Site damage has already been modified and the striker has already
    /// interacted. Only the receiving unit's strike prevention is still due.
    pub(crate) fn redirected_strike(
        state: &mut GameState,
        source: CardId,
        hits: impl IntoIterator<Item = Hit>,
        unit_source: Option<UnitSource>,
    ) -> Self {
        Self::prepare_hits(state, source, hits, None, unit_source, true)
    }

    fn prepare_hits(
        state: &mut GameState,
        source: CardId,
        hits: impl IntoIterator<Item = Hit>,
        strike: Option<PreparedStrike>,
        unit_source: Option<UnitSource>,
        strike_damage: bool,
    ) -> Self {
        let unit_source = strike.map(PreparedStrike::unit_source).or(unit_source);
        let mut totals = smallvec::SmallVec::<[(u16, DamageAmount); MAX_RECIPIENTS]>::new();
        let mut group = DamageGroup::default();
        let origin = strike.as_ref().map_or(
            Origin::effect(unit_source.map(UnitSource::id)),
            PreparedStrike::origin,
        );
        for mut hit in hits {
            if !strike_damage || strike.is_some() {
                hit.settle(state, origin);
            }
            if let Some(strike) = strike {
                strike.striking(hit.struck).plan_splash(state, hit.amount);
            }
            let id = hit.recipient;
            let Some(index) = state.unit_index(id) else {
                continue;
            };
            let mut amount = if strike_damage {
                prepare_contribution_from(state, index, Some(source), hit.amount, unit_source, &mut group)
            } else {
                prepare_effect_in_group(state, index, Some(source), hit.amount, unit_source, &mut group)
            };
            amount.redirected = hit.redirected && amount.reduced > 0;
            amount.draw_on_death = hit.draw_on_death && amount.reduced > 0;
            if amount.incoming > 0 {
                if let Some((_, total)) = totals.iter_mut().find(|(unit_id, _)| *unit_id == id) {
                    total.add(amount);
                } else {
                    totals.push((id, amount));
                }
            }
        }
        let barriers = group.finish_with_choices(state);
        // Count a hit before prevention, including a fully prevented hit.
        // Strikes have their own timing and can interact even at zero power.
        let ability_source = unit_source.filter(|_| !strike_damage && !totals.is_empty());
        let hits = H::collect(
            totals.into_iter().map(|(id, amount)| Impact::prepare(state, id, amount, strike_damage))
                .chain(barriers.into_iter().map(Some)),
        );
        Self { chooser: None, ability_source, strike, hits, lethal_effect: false }
    }

    pub(crate) fn pending_barriers(active: PlayerId, hits: SmallVec<[Impact; 2]>) -> Self {
        let hits = H::collect(hits.into_iter().map(Some));
        let chooser = if prevention_choices(hits.as_ref(), active).next().is_some() { active } else { 1 - active };
        Self {
            chooser: Some(chooser),
            hits,
            strike: None, ability_source: None, lethal_effect: false,
        }
    }

    pub(crate) fn for_strike(state: &mut GameState, strike: PreparedStrike) -> Self {
        let (id, amount) = strike.damage();
        Self::build(state, strike.source(), [Hit::direct(id, amount)], Some(strike))
    }

    pub(crate) fn strike(&self) -> Option<PreparedStrike> {
        self.strike
    }

    pub(crate) fn chooser(&self) -> PlayerId {
        self.chooser.expect("waiting damage prevention")
    }

    pub(crate) fn choices(&self) -> impl Iterator<Item = PreventionChoice> + '_ {
        prevention_choices(self.hits.as_ref(), self.chooser())
    }

    pub(crate) fn prevent(&mut self, state: &mut GameState, id: u16, effect: DamagePrevention) {
        choose_prevention(state, self.hits.as_mut(), id, effect);
    }

    pub(crate) fn advance(
        self,
        state: &mut GameState,
        source: CardId,
        credit: Option<(crate::ecs::credit::Cause, u16)>,
        mut on_damage: impl FnMut(&mut GameState, u16),
    ) -> Option<Self> {
        self.advance_group(state, source, credit, &[], |s, id, _| on_damage(s, id))
    }

    pub(crate) fn awaiting_prevention(&mut self, state: &mut GameState) -> bool {
        self.chooser = advance_prevention(state, self.hits.as_mut());
        self.chooser.is_some()
    }

    pub(crate) fn advance_group(
        mut self,
        state: &mut GameState,
        source: CardId,
        credit: Option<(crate::ecs::credit::Cause, u16)>,
        group: &[PreparedStrike],
        mut on_damage: impl FnMut(&mut GameState, u16, i16),
    ) -> Option<Self> {
        if self.awaiting_prevention(state) {
            return Some(self);
        }

        let lethal = self.strike.map_or_else(
            || {
                let spell_lethal = source.def().card_type == CardType::Magic
                    && source.def().keywords.has(crate::cards::Keywords::LETHAL);
                let ability_lethal = credit
                    .filter(|(cause, _)| *cause == crate::ecs::credit::Cause::Ability)
                    .is_some_and(|(_, unit)| UnitSource::new(unit, false).is_lethal(state));
                self.lethal_effect || spell_lethal || ability_lethal
            },
            PreparedStrike::lethal,
        );
        let mut death_blows = 0;
        let mut damage_dealt: i16 = 0;
        for hit in self.hits.into_iter().flatten().filter(|hit| hit.amount > 0) {
            if let Some(index) = state.unit_index(hit.unit_id) {
                let dealer = credit.map(|(_, id)| id)
                    .or_else(|| self.strike.map(|strike| strike.unit_source().id()))
                    .and_then(|id| state.unit_index(id))
                    .map_or(state.active_player, |i| state.units[i].controller);
                death_blows |= crate::effects::apply_damage_by(state, index, hit.amount, hit.times, lethal, dealer);
                damage_dealt = damage_dealt.saturating_add(hit.amount);
                on_damage(state, hit.unit_id, hit.amount);
                if let Some((cause, source)) = credit {
                    state.kill_credit.record(cause, Some(source), Some(hit.unit_id));
                }
                if hit.draw_on_death {
                    state.kill_credit.record_redirect_death_draw(hit.unit_id);
                }
                if hit.redirected
                    && let Some(strike) = self.strike
                {
                    strike.credit_recipient(state, hit.unit_id);
                }
            }
        }
        if let Some(strike) = self.strike {
            strike.heal(state, damage_dealt);
            if group.is_empty() {
                strike.finish(state, death_blows);
            } else {
                for prepared in group {
                    prepared.finish(state, 0);
                }
                crate::effects::finish_death_blows(state, death_blows);
            }
        } else {
            if let Some(unit) = self.ability_source {
                unit.finish_damage(state);
            }
            crate::effects::finish_death_blows(state, death_blows);
        }
        None
    }
}
#[cfg(test)]
mod usage_tests {
    use super::*;
    use crate::{
        cards::card_by_name,
        effects::{banish_minion, summon_token_at},
        engine::{DeckSpec, create_game},
        grid::Region,
        state::{Artifact, Site},
    };
    fn card(name: &str) -> CardId {
        card_by_name(name).unwrap()
    }
    fn realm() -> GameState {
        let deck = || DeckSpec {
            avatar: card("Sorcerer"),
            spellbook: vec![],
            atlas: vec![],
            collection: vec![],
        };
        let mut state = create_game([deck(), deck()], 42);
        state.turn = 5;
        state.sites[6] = Some(Site::played(card("Pond"), 0, 6));
        state
    }
    fn spawn(s: &mut GameState, name: &str) -> u16 {
        summon_token_at(s, name, 0, 6, Region::Surface).unwrap()
    }
    fn plate(s: &mut GameState, bearer: Option<u16>) -> u16 {
        let id = s.alloc_id();
        s.artifacts.push(Artifact {
            id,
            card: card("Plate of the Whale"),
            owner: 0,
            controller: 0,
            sq: 6,
            region: Region::Surface,
            carried_by: bearer,
            tapped: false,
            facing: 0,
        });
        id
    }
    fn impact(s: &GameState, id: u16) -> Impact {
        Impact::new(
            s,
            id,
            DamageAmount {
                incoming: 1,
                after_active: 1,
                reduced: 1,
                ..Default::default()
            },
        )
        .unwrap()
    }
    fn prevent(s: &mut GameState, id: u16) -> bool {
        let idx = s.unit_index(id).unwrap();
        prevents_batch(s, idx)
    }
    #[test]
    fn stale_prevention_masks_do_not_suspend_an_automatic_or_unprotected_hit() {
        let mut s = realm();
        let id = spawn(&mut s, "Paladins of Bazia");
        let index = s.unit_index(id).unwrap();
        s.units[index].ward = true;
        plate(&mut s, Some(id));
        let hit = impact(&s, id);
        assert_eq!(hit.prevention.as_ref().unwrap().effects(&s).count(), 2);
        s.artifacts[0].carried_by = None;
        for ward in [false, true] {
            s.units[index].ward = ward;
            let mut hits = [Some(hit.clone())];
            assert_eq!(advance_prevention(&mut s, &mut hits), None);
            assert_eq!(hits[0].as_ref().unwrap().amount, if ward { 0 } else { 1 });
            assert!(!s.units[index].ward);
            assert!(!s.prevention_used(id, PreventionKind::Bearer, s.turn));
        }
    }

    #[test]
    fn protections_stack_and_follow_the_recipient_through_transfer() {
        let mut s = realm();
        let a = spawn(&mut s, "Tufted Turtles");
        let b = spawn(&mut s, "Paladins of Bazia");
        let i = s.unit_index(a).unwrap();
        s.units[i].power_mod += 6;
        s.units[i].ward = true;
        plate(&mut s, Some(a));
        let pending = impact(&s, a);
        use DamagePrevention::*;
        let offered = |s: &GameState| {
            impact(s, a)
                .prevention
                .unwrap()
                .effects(s)
                .collect::<Vec<_>>()
        };
        assert_eq!(offered(&s), [Spend(PreventionKind::Bearer), Spend(PreventionKind::Printed), Ward]);
        // Abandoning the uncommitted batch must leave all three available.
        assert_eq!(pending.amount, 1);
        let mut stale = [Some(pending)];
        s.artifacts[0].carried_by = Some(b);
        choose_prevention(&mut s, &mut stale, a, Spend(PreventionKind::Bearer));
        assert_eq!(stale[0].as_ref().unwrap().amount, 1);
        s.artifacts[0].carried_by = Some(a);
        assert_eq!(offered(&s), [Spend(PreventionKind::Bearer), Spend(PreventionKind::Printed), Ward]);
        let mut hits = [Some(impact(&s, a))];
        choose_prevention(&mut s, &mut hits, a, Spend(PreventionKind::Printed));
        assert_eq!(offered(&s), [Spend(PreventionKind::Bearer), Ward]);
        assert!(prevent(&mut s, a));
        assert!(s.units[i].ward);
        s.artifacts[0].carried_by = Some(b);
        assert!(prevent(&mut s, b));
        s.artifacts[0].carried_by = Some(a);
        assert_eq!(offered(&s), [Ward]);
        assert!(prevent(&mut s, a));
        assert!(!prevent(&mut s, a));
        s.turn += 1;
        assert_eq!(offered(&s), [Spend(PreventionKind::Bearer), Spend(PreventionKind::Printed)]);
    }
    #[test]
    fn uses_survive_compaction_transform_and_archive_but_not_departure() {
        let mut s = realm();
        let first = spawn(&mut s, "Foot Soldier");
        let host = spawn(&mut s, "Tufted Turtles");
        let old = s.unit_index(host);
        let mut branch = s.clone();
        assert!(prevent(&mut s, host));
        assert!(prevent(&mut branch, host));
        banish_minion(&mut s, first, false);
        assert_ne!(old, s.unit_index(host));
        assert!(!prevent(&mut s, host));
        crate::archive::capture(&mut s);
        branch.clone_from(&s);
        crate::ecs::identity::transform_minion(&mut branch, 0, host, card("Foot Soldier"));
        crate::ecs::identity::transform_minion(&mut branch, 0, host, card("Tufted Turtles"));
        assert!(!prevent(&mut branch, host));
        branch.turn += 1;
        assert!(prevent(&mut branch, host));
        assert!(!prevent(&mut s, host));
        // The archive restores live occurrences, not banished physical cards.
        s.turn += 1;
        assert!(prevent(&mut s, host));
        s.turn -= 1;
        let source = spawn(&mut s, "Kairos the Archivist");
        crate::archive::restore(&mut s, source, true);
        assert!(!prevent(&mut s, host));
        banish_minion(&mut branch, host, false);
        assert!(!branch.prevention_used(host, PreventionKind::Printed, branch.turn));
        #[cfg(feature = "serde")]
        assert_eq!(
            crate::ecs::snapshot::capture(&s)["units"][s.unit_index(host).unwrap()]["turtle_prevented_turn"],
            s.turn
        );
    }
    #[test]
    fn animated_bearer_has_the_same_protection_in_prepared_and_direct_damage() {
        let mut s = realm();
        s.sites[5] = Some(Site::played(card("Infusion Factory"), 0, 5));
        let id = plate(&mut s, None);
        crate::ecs::animation::sync(&mut s);
        let i = s.unit_index(id).unwrap();
        s.units[i].power_mod += 5;
        assert!(prevent(&mut s.clone(), id));
        let mut hits = [Some(impact(&s, id))];
        assert_eq!(advance_prevention(&mut s, &mut hits), None);
        assert_eq!(hits[0].as_ref().unwrap().amount, 0);
        assert!(!prevent(&mut s, id));
    }
}
