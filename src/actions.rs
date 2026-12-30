//! Fast, zero-string-lookup legal action enumeration for sorcery-engine.

mod cargo;
pub use cargo::{CargoGroup, GroupedActions};
mod order;
pub(crate) mod registered;
pub(crate) mod types;
pub use types::*;

use crate::cards::{CardId, CardType, Keywords};
use crate::combat::{can_move_or_attack, attack_targets};
use crate::effects::{NoopRegistry, ScriptRegistry, TargetSpec, TrapAbility};
use crate::grid::{Loc, NUM_SQUARES, Region, bit};
use crate::movement::offer_paths;
use crate::sites::play::{self as site_play, SiteFollowUp};
use smallvec::SmallVec;
use crate::state::{GameState, Phase, PlayerId, Unit};

pub(crate) fn magic_locations_at_origin(
    state: &GameState,
    caster: &Unit,
    spec: TargetSpec,
    mut add: impl FnMut(Option<u8>, Option<u16>),
) {
    use crate::ecs::geometry;
    debug_assert!(matches!(spec, TargetSpec::Site | TargetSpec::Square));
    let origin = Loc { sq: caster.sq, region: caster.region };
    let regions = geometry::regions_at(state, origin);
    let shares_region = |at| regions & geometry::regions_at(state, at) != 0;
    let terrain = state.terrain_masks();
    for sq in 0..NUM_SQUARES as u8 {
        let square = bit(sq);
        if spec == TargetSpec::Site && state.sites[usize::from(sq)].is_none() {
            continue;
        }
        if [Region::Surface, Region::Underground, Region::Underwater, Region::Void]
            .into_iter().any(|region| terrain.locations(region) & square != 0
                && shares_region(Loc { sq, region }))
        {
            add(Some(sq), None);
        }
    }
}

/// Enumerate targets from the spell and the declared location of its caster.
/// Source restrictions apply to a target, never to a non-targeted ally choice.
pub(crate) fn magic_targets_at_origin(
    state: &GameState,
    caster: &Unit,
    spell: CardId,
    mut add: impl FnMut(Option<u8>, Option<u16>),
) {
    use crate::ecs::geometry;
    let spec = crate::catalog::magic::target_spec(spell);
    if spec == TargetSpec::None {
        add(None, None);
        return;
    }
    if spec.chooses_recipient(spell) || spec.chooses_geometry() {
        spec.offer_recipient_cast(state, caster, spell, add);
        return;
    }
    if spec.needs_explicit_choices() {
        spec.magic_choices(state, caster, spell, add);
        return;
    }
    let origin = Loc { sq: caster.sq, region: caster.region };
    let regions = geometry::regions_at(state, origin);
    let shares_region = |at| regions & geometry::regions_at(state, at) != 0;
    match spec {
        TargetSpec::Unit | TargetSpec::EnemyUnit => {
            for unit in &state.units {
                if (spec == TargetSpec::EnemyUnit && unit.controller == caster.controller)
                    || !crate::catalog::magic::can_target_unit(state, caster, spell, unit)
                {
                    continue;
                }
                for at in geometry::locations(state, unit).filter(|&at| shares_region(at)) {
                    add(Some(at.sq), Some(unit.id));
                }
            }
        }
        TargetSpec::Site | TargetSpec::Square => magic_locations_at_origin(state, caster, spec, add),
        TargetSpec::Artifact => {
            let mut squares = 0;
            for artifact in &state.artifacts {
                if shares_region(Loc { sq: artifact.sq, region: artifact.region })
                    && artifact.carried_by.and_then(|id| state.unit_index(id))
                        .is_none_or(|index| state.sees_past_stealth(caster.id, caster.controller, &state.units[index]))
                {
                    squares |= bit(artifact.sq);
                }
            }
            for sq in geometry::squares(squares) {
                add(Some(sq), None);
            }
        }
        _ => unreachable!("nonstandard target handled before ordinary magic choices"),
    }
}

impl TargetSpec {
    pub(crate) fn needs_explicit_choices(self) -> bool {
        matches!(self, Self::EvilMinion | Self::UnitInRegion | Self::NearbyUnit | Self::NearbyMinion | Self::CasterOrAlliedWard | Self::Smite | Self::LocationWithinTwoSteps | Self::WaterSite | Self::LandSite | Self::MinionOrArtifact | Self::RandomUnitAtLocation | Self::Boil | Self::Extinguish | Self::NearbySite | Self::Sleep | Self::Incinerate | Self::CastIntoExile | Self::Bless | Self::AlliedSite | Self::SiteWithinTwoSteps | Self::AdjacentMinion | Self::NearbyAlliedUndead | Self::MortalMinion | Self::AnyMinion | Self::WoundedMinion | Self::AllyMinion | Self::CemeteryMinion | Self::NearbyArtifactOrDisabledMinion | Self::MinionAtCaster | Self::OtherMinion { .. } | Self::FireHarpoons | Self::EnemyMinion | Self::EvilAllyUnit | Self::IntoTheAbyss | Self::AnyAvatar | Self::Opponent | Self::PlayerAvatar | Self::Telekinesis | Self::TrialByWater | Self::Slide | Self::SacrificeUndead | Self::Duel | Self::NearbyEvilMinion | Self::AnySite | Self::PushLocation(_) | Self::GroupLocation(_) | Self::MoverWithTappedVictim)
    }

    pub(crate) fn unit_square_is_optional(self) -> bool {
        matches!(self, Self::UnitInRegion | Self::NearbyUnit)
    }

    // Enumerate the choices used both by the bot and by direct action validation.
    pub(crate) fn magic_choices(
        self,
        state: &GameState,
        caster: &Unit,
        spell: CardId,
        mut add: impl FnMut(Option<u8>, Option<u16>),
    ) {
        match self {
            Self::UnitInRegion | Self::NearbyUnit | Self::NearbyMinion | Self::Smite => {
                let smite = self == Self::Smite;
                for unit in &state.units {
                    if (!smite || unit.controller != caster.controller)
                        && (self != Self::NearbyMinion || !unit.is_avatar)
                        && (if self == Self::UnitInRegion {
                            crate::ecs::geometry::shares_region(state, Loc { sq: caster.sq, region: caster.region }, unit)
                        } else {
                            crate::ecs::geometry::in_proximity(state, caster, unit, !smite)
                        })
                        && crate::catalog::magic::can_target_unit(state, caster, spell, unit)
                    {
                        add(self.unit_square_is_optional().then_some(unit.sq), Some(unit.id));
                    }
                }
            }
            Self::LocationWithinTwoSteps => {
                let mut locations = locations_within_two_steps(state, Loc { sq: caster.sq, region: caster.region });
                while locations != 0 {
                    let sq = locations.trailing_zeros() as u8;
                    locations &= locations - 1;
                    add(Some(sq), None);
                }
            }
            Self::WaterSite | Self::LandSite => {
                let terrain = state.terrain_masks();
                let sites = if self == Self::WaterSite { terrain.water } else { terrain.land };
                let mut choices = match caster.region {
                    Region::Surface => sites,
                    Region::Underground => sites & terrain.land,
                    Region::Underwater => sites & terrain.water,
                    Region::Void => 0,
                };
                while choices != 0 {
                    let sq = choices.trailing_zeros() as u8;
                    choices &= choices - 1;
                    add(Some(sq), None);
                }
            }
            Self::RandomUnitAtLocation => {
                let terrain = state.terrain_masks();
                let mut locations = match caster.region {
                    Region::Surface => terrain.land | terrain.water,
                    Region::Underground => terrain.land,
                    Region::Underwater => terrain.water,
                    Region::Void => terrain.void,
                };
                while locations != 0 {
                    let sq = locations.trailing_zeros() as u8;
                    locations &= locations - 1;
                    add(Some(sq), None);
                }
            }
            Self::Boil | Self::Extinguish | Self::NearbySite | Self::Sleep | Self::Incinerate | Self::CastIntoExile => {
                crate::catalog::magic::magic_choices(self, state, caster, spell, add);
            }
            Self::SiteWithinTwoSteps
            | Self::AdjacentMinion
            | Self::AnyMinion
            | Self::WoundedMinion
            | Self::NearbyArtifactOrDisabledMinion
            | Self::MinionAtCaster
            | Self::OtherMinion { .. } => {
                crate::catalog::targeted_magic::magic_choices(self, state, caster, spell, add);
            }
            Self::FireHarpoons
            | Self::EnemyMinion
            | Self::IntoTheAbyss
            | Self::AnyAvatar
            | Self::Opponent
            | Self::PlayerAvatar
            | Self::Telekinesis
            | Self::TrialByWater => {
                crate::catalog::immediate_magic::magic_choices(self, state, caster, spell, add);
            }
            Self::Duel => crate::catalog::special_actions::magic_choices(self, state, caster, spell, add),
            Self::NearbyEvilMinion => crate::catalog::zone_choices::magic_choices(state, caster, spell, add),
            Self::AnySite => crate::catalog::area_effects::magic_choices(state, caster, add),
            Self::PushLocation(_) | Self::GroupLocation(_) | Self::MoverWithTappedVictim => {
                crate::catalog::spell_sequences::magic_choices(self, state, caster, add)
            }
            Self::MinionOrArtifact => crate::movement::subsurface::card_choices(state, caster, spell, |id| add(None, Some(id))),
            _ => unreachable!("target spec uses standard casting choices"),
        }
    }
}

pub(crate) fn locations_within_two_steps(state: &GameState, from: Loc) -> u32 {
    state.terrain_masks().within_steps(from.region, bit(from.sq), 2)
}

pub(crate) fn persecutor_choices(state: &GameState, source: &Unit, mut add: impl FnMut(Option<u8>, Option<u16>)) {
    let Some(crate::generated_rule_permissions::AvatarActivation::StepTowardClosestEvil { may_brand_enemy }) = source.card.avatar_activation() else { return };
    if state.persecutor_used || source.is_disabled() || source.silenced {
        return;
    }
    for unit in &state.units {
        if may_brand_enemy && unit.controller != source.controller {
            add(None, Some(unit.id));
        }
    }
    let keywords = state.unit_keywords(source);
    if source.region != Region::Surface || keywords.has(Keywords::IMMOBILE) {
        return;
    }
    let targets = state.units.iter()
        .filter(|unit| !unit.is_avatar && state.treats_as_evil(unit, source.controller))
        .flat_map(|unit| crate::ecs::geometry::locations(state, unit))
        .filter(|at| at.region == source.region)
        .fold(0, |mask, at| mask | bit(at.sq));
    for sq in crate::ecs::geometry::squares(crate::movement::closest_steps(state, source, targets)) {
        add(Some(sq), None);
    }
}

pub(crate) fn artifact_choices(state: &GameState, unit: &Unit) -> (u16, u16) {
    if unit.is_disabled() || state.artifacts.is_empty() {
        return (0, 0);
    }
    let can_pick_up = unit.turn_actions & Unit::PICKED_UP == 0;
    let banned = state.artifact_carrying_bans();
    let can_drop = unit.turn_actions & (Unit::DROPPED | Unit::INTERACTED) == 0;
    let steal_limit = crate::abilities_layer::active_rule(state, unit, |card| match card.equipment_permission() {
        Some(crate::generated_rule_permissions::EquipmentPermission::PickUpCarried { maximum_cost }) => Some(maximum_cost),
        _ => None,
    });
    let (mut pickup, mut drop) = (0, 0);
    for (slot, artifact) in state.artifacts.iter().enumerate() {
        let card = artifact.card.def();
        if artifact.carried_by == Some(unit.id) {
            if can_drop && crate::catalog::equipment_rules::can_drop_artifact(state, unit, artifact) {
                drop |= 1 << slot;
            }
        } else if can_pick_up && banned[artifact.region as usize] & bit(artifact.sq) == 0
            && crate::ecs::geometry::occupies(state, unit, crate::grid::Loc { sq: artifact.sq, region: artifact.region })
            && !card.is_monument && !card.keywords.has(Keywords::AUTOMATON)
            && (artifact.carried_by.is_none() || steal_limit.is_some_and(|max|card.cost.unwrap_or(0) <= max))
        {
            pickup |= 1 << slot;
        }
    }
    (pickup, drop)
}

pub(crate) fn can_pick_up(state: &GameState, unit: &Unit) -> bool {
    unit.turn_actions & Unit::PICKED_UP == 0
        && state.artifact_carrying_bans()[unit.region as usize] & bit(unit.sq) == 0
}

pub(crate) fn unit_cargo_choices(state: &GameState, carrier: &Unit) -> (u64, u64) {
    let Some(permission) = crate::ecs::attachment::UnitTransport::of(state, carrier) else {
        return (0, 0);
    };
    if matches!(permission, crate::ecs::attachment::UnitTransport::Belly | crate::ecs::attachment::UnitTransport::Constricted) {
        return (0, 0);
    }
    let can_take = permission.has_room(state, carrier, 1) && carrier.turn_actions & Unit::PICKED_UP == 0;
    let can_drop = carrier.turn_actions & (Unit::DROPPED | Unit::INTERACTED) == 0;
    let mut ancestors = 0u64;
    let mut parent = carrier.carried_by;
    while let Some(slot) = parent.and_then(|id| state.unit_index(id)) {
        let bit = 1 << slot;
        if ancestors & bit != 0 {
            return (0, 0);
        }
        ancestors |= bit;
        parent = state.units[slot].carried_by;
    }
    let (mut pickup, mut drop) = (0, 0);
    for (slot, unit) in state.units.iter().enumerate() {
        let bit = 1u64 << slot;
        if can_drop && unit.carried_by == Some(carrier.id) {
            drop |= bit;
        } else if can_take && permission.allows_in_state(state, carrier, unit)
            && unit.carried_by.is_none() && unit.cage().is_none()
            && crate::catalog::special_actions::within_pickup_reach(state, permission, carrier, unit) && ancestors & bit == 0
            && !crate::movement::protected_from_forced_move(state, carrier.controller, unit)
        {
            pickup |= bit;
        }
    }
    (pickup, drop)
}

pub(crate) fn available_trap<R: ScriptRegistry>(
    state: &GameState,
    player: PlayerId,
    site: &crate::state::Site,
    registry: &R,
) -> Option<TrapAbility> {
    if site.controller != player || site.is_rubble {
        return None;
    }
    let ability = enabled_trap(state, player, site, site.face_down?, registry)?;
    (state.available_mana(player) >= u16::from(ability.mana)).then_some(ability)
}

pub(crate) fn enabled_trap<R: ScriptRegistry>(
    state: &GameState,
    player: PlayerId,
    site: &crate::state::Site,
    card: CardId,
    registry: &R,
) -> Option<TrapAbility> {
    let native = if let Some(crate::generated_rule_permissions::ShotTrigger::DistinctDirections { mana, .. }) = card.shot_trigger() {
        Some(TrapAbility {
            mana,
            thresholds: crate::cards::Thresholds::default(),
            effect: crate::effects::TrapEffect::DistinctDirections,
        })
    } else {
        match card.trap_rule() {
            Some(crate::generated_rule_permissions::TrapRule::RollBoulderFromCollection{mana}) => Some(TrapAbility {
                mana,
                thresholds: crate::cards::Thresholds::default(),
                effect: crate::effects::TrapEffect::Bouldermaw,
            }),
            _ => crate::movement::traps::MovementTrap::for_card(card).map(|effect| TrapAbility {
                mana: effect.mana(),
                thresholds: crate::cards::Thresholds::default(),
                effect: crate::effects::TrapEffect::Movement(effect),
            }),
        }
    };
    let ability = native.or_else(|| registry.trap_ability(card))?;
    (!state.site_is_silenced(site.sq)
        && !state.acid_rain_at(site.sq)
        && !crate::courts::site_is_disabled(state, site)
        && state.thresholds_of(player).meets(ability.thresholds)).then_some(ability)
}

/// Enumerate decisions without registered card hooks.
/// For ordinary play use [`GameState::actions`]. For a custom registry use [`expand_actions_with`].
pub fn expand_actions_without_hooks(state: &GameState, player: PlayerId) -> Vec<Action> {
    expand_actions_with(state, player, &NoopRegistry)
}

pub fn expand_actions_with<R: ScriptRegistry>(
    state: &GameState,
    player: PlayerId,
    registry: &R,
) -> Vec<Action> {
    let mut out = Vec::with_capacity(64);
    expand_actions_into_with(state, player, registry, &mut out);
    out
}

/// Enumerate decisions without registered card hooks.
/// For ordinary play use [`GameState::actions`]. For a custom registry use [`expand_actions_into_with`].
pub fn expand_actions_into_without_hooks(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    expand_actions_into_with(state, player, &NoopRegistry, out);
}

pub fn expand_actions_into_with<R: ScriptRegistry>(
    state: &GameState,
    player: PlayerId,
    registry: &R,
    out: &mut Vec<Action>,
) {
    expand(state, player, registry, out, Scope::All);
}

enum Scope<'a, 'b> {
    All,
    DirectCombat,
    Adaptive(&'b mut Vec<CargoGroup<'a>>),
    Grouped(&'b mut Vec<CargoGroup<'a>>),
}

pub(crate) fn grouped<'a>(
    state: &'a GameState, player: PlayerId, registry: &impl ScriptRegistry,
) -> GroupedActions<'a> {
    let mut result = GroupedActions::default();
    expand(state, player, registry, &mut result.actions, Scope::Grouped(&mut result.cargo));
    result
}

// Keep existing offer order for ordinary positions. Bound only cargo subsets,
// independently of pointer width. Larger loads remain selectable by live ID.
const MAX_FLAT_CARGO: u64 = 65_535;

pub(crate) fn adaptive<'a>(
    state: &'a GameState, player: PlayerId, registry: &impl ScriptRegistry, out: &mut Vec<Action>,
) -> Vec<CargoGroup<'a>> {
    let mut groups = Vec::new();
    expand(state, player, registry, out, Scope::Adaptive(&mut groups));
    groups
}

fn expand<'a>(
    state: &'a GameState, player: PlayerId, registry: &impl ScriptRegistry,
    out: &mut Vec<Action>, scope: Scope<'a, '_>,
) {
    if player >= 2 || (state.turn_controlled && player != state.action_player()) {
        out.clear();
        return;
    }
    let player = if state.turn_controlled { state.action_seat() } else { player };
    expand_without_priority(state, player, registry, out, scope);
    if !state.prohibited_spells.is_empty() {
        out.retain(|&a| !crate::engine::offered_spell(state, player, a).is_some_and(|id| state.spell_prohibited(id)));
    }
    crate::resolution::target_priority::filter(state,out);
}

/// Direct attacks and destination moves in legal action order. Path declarations
/// and ranged abilities are outside this subset. A mandatory target or borrowed
/// ability can depend on the full offer list, so retain normal expansion there.
pub fn direct_combat_actions<R: ScriptRegistry>(
    state: &GameState, player: PlayerId, registry: &R,
) -> Vec<Action> {
    if player >= 2 {
        return Vec::new();
    }
    let mut out = Vec::new();
    if state.turn_controlled || crate::abilities_layer::any_active(state)
        || crate::catalog::minion_triggers::has_attack_obligations(state)
        || site_play::void_under_avatar(state, player).is_some()
    {
        adaptive(state, player, registry, &mut out);
    } else {
        expand_without_priority(state, player, registry, &mut out, Scope::DirectCombat);
    }
    out.retain(|a| matches!(a, Action::AttackUnit { .. } | Action::AttackUnitAt { .. }
        | Action::AttackSite { .. } | Action::MoveUnit { .. } | Action::MoveAndAttack { .. }));
    out
}

fn offer_hand_sites(state: &GameState, player: PlayerId, av: &crate::state::Unit, out: &mut Vec<Action>) {
    site_play::offer_hand_sites(state, player, av, site_play::avatar_site_mask(state, player), out);
}

// RB26.10 p. 16. The first player skips the normal draw.
pub(crate) fn offer_home_sites(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    let Some(av) = state.avatar_of(player) else { return };
    if av.card.plays_only_from_atlas() {
        site_play::offer_atlas_sites(state, player, av, out);
    } else if site_play::can_play_hand_site(av) && state.sites[av.sq as usize].is_none() {
        offer_hand_sites(state, player, av, out);
    }
}

fn offer_movement<R: ScriptRegistry>(
    state: &GameState, player: PlayerId, registry: &R, terrain: crate::grid::TerrainMasks,
    direct_only: bool, out: &mut Vec<Action>,
) {
    let mut silence = None;
    let movement_hooks = state.sites.iter().flatten().fold(0, |mask, site| {
        if !site.is_rubble
            && (registry.site_movement(site.card).is_some() || registry.site_movement_damage(site.card).is_some())
            && *silence.get_or_insert_with(|| state.site_silence_mask()) & bit(site.sq) == 0
        {
            mask | bit(site.sq)
        } else { mask }
    }) | crate::sites::rules::damaging_walls(state, terrain.wrap).fold(0, |mask, (wall, _)| mask | wall.sq_mask);
    for unit in state.units.iter().filter(|unit| can_move_or_attack(state, player, unit)) {
        if !direct_only && crate::combat::projectile::ranged_range(state, unit) > 0 {
            out.extend(crate::grid::CardinalDirection::ALL.into_iter().map(|direction| {
                Action::ShootRanged { unit_id: unit.id, direction }
            }));
        }
        let start = Loc { sq: unit.sq, region: unit.region };
        let attacker_id = unit.id;
        for target in attack_targets(state, unit, start) {
            out.push(match target {
                AttackTarget::Unit(target_id) => Action::AttackUnit { attacker_id, target_id },
                AttackTarget::UnitAt { unit_id: target_id, at } => Action::AttackUnitAt { attacker_id, target_id, at },
                AttackTarget::Site => Action::AttackSite { attacker_id, sq: start.sq },
                AttackTarget::SiteAt(sq) => Action::AttackSite { attacker_id, sq },
            });
        }
        if !direct_only {
            out.push(Action::MoveByPath { unit_id: unit.id, path: Default::default(), attack: None });
        }
        let range = state.movement_range(unit);
        let masks = crate::movement::destinations(state, unit, terrain);
        let free_steps = range > 0 && crate::catalog::minion_restrictions::has_free_steps(state, unit);
        let may_trigger_submerge = crate::movement::has_movement_rule(
            state, unit, crate::movement::MovementRule::DragOnSubmerge,
        )
            && masks[Region::Underwater as usize] != 0
            && (start.region == Region::Surface || masks[Region::Surface as usize] != 0);
        let burning = range > 1 && crate::catalog::forced_travel::burning(state, unit.id);
        let path_matters = burning || (range > 1 && crate::ecs::geometry::expands(unit))
            || ((range > 1 || free_steps)
            && (may_trigger_submerge
                || (movement_hooks | crate::catalog::druid::damaging_sites(state, unit)) & masks.iter().fold(bit(start.sq), |all, squares| all | squares) != 0))
            || crate::catalog::artifacts_avatars::undead_in_arcade_row(state, unit)
            || crate::catalog::site_triggers::updraft_ridge_in(
                state, unit, if unit.footprint.is_some() {
                    terrain.land | terrain.water
                } else {
                    bit(start.sq) | masks[Region::Surface as usize]
                },
            );
        if path_matters {
            if direct_only { continue; }
            offer_paths(state, unit, terrain, range, |path| {
                out.push(Action::MoveByPath { unit_id: unit.id, path, attack: None });
            });
            continue;
        }
        for (region, mut squares) in [Region::Surface, Region::Underground, Region::Underwater, Region::Void]
            .into_iter().zip(masks)
        {
            while squares != 0 {
                let sq = squares.trailing_zeros() as u8;
                squares &= squares - 1;
                let dest = Loc { sq, region };
                if (dest == start && !crate::ecs::geometry::expands(unit)) || sq as usize >= NUM_SQUARES {
                    continue;
                }
                out.push(Action::MoveUnit { unit_id: unit.id, dest });
            }
        }
    }
}

pub(crate) fn offer_avatar(state: &GameState, player: PlayerId, av: &Unit, out: &mut Vec<Action>) {
    crate::catalog::water_avatar::offer(state, av, out);
    crate::catalog::witch::offer(state, player, av, out);
    crate::catalog::druid::offer(state, av, out);
    crate::catalog::rift::offer_activation(state, av, out);
    if av.card.avatar_activation().is_some() {
        persecutor_choices(state, av, |target_sq, target_unit| {
            out.push(Action::ActivateAbility {
                source_id: av.id,
                ability: Activation::Printed { slot: 0, target_sq, target_unit },
            });
        });
    }
    site_play::offer_atlas_sites(state, player, av, out);
    site_play::offer_collection_sites(state, player, av, out);
    if site_play::can_play_hand_site(av) {
        offer_hand_sites(state, player, av, out);
    }
    if site_play::can_draw_site(state, player, av) {
        out.push(Action::AvatarDrawSite);
    }
}

pub(crate) fn offer_unit<R: ScriptRegistry>(state: &GameState, unit: &Unit, registry: &R, out: &mut Vec<Action>) {
    if matches!(unit.card.interaction(),Some(crate::generated_rule_permissions::Interaction::TapNextFreeCastHere{..})) {
        crate::casting::destination_grant::caelestis_locations(state, unit, |target_sq, _| {
            out.push(Action::ActivateAbility {
                source_id: unit.id,
                ability: Activation::Printed { slot: 0, target_sq, target_unit: None },
            });
        });
    } else if let Some(ability) = registry.unit_ability(unit.card, 0) {
        ability.legal_choices(state, unit, 0, |choice| out.push(Action::activate(unit.id, choice)));
    }
    crate::catalog::minion_conditions::skeleton_sacrifice_choices(state, unit, out);
}

fn expand_without_priority<'a, R: ScriptRegistry>(
    state: &'a GameState, player: PlayerId, registry: &R, out: &mut Vec<Action>, mut scope: Scope<'a, '_>,
) {
    out.clear();
    if state.phase == Phase::Over {
        return;
    }
    if let Some((interrupt, chooser)) = state.interrupt() {
        use crate::ecs::interrupt::Interrupt::*;
        if chooser == player {
            match interrupt {
                Revelation => crate::revelation::offer(state, registry, out),
                Stitch => crate::catalog::stitch::offer(state, out),
                Pursuit => crate::movement::pursuit::offer(state, out),
                Shot => crate::movement::shot::offer(out),
                RouteDeclaration => state.route_declaration.as_ref().expect("pending route").offer(state, out),
                CastDeclaration => crate::casting::costs::offer(state, player, out),
            }
        }
        return;
    }
    if let Some(flow) = &state.death_flow && flow.response_window().is_some() {
        flow.actions(player, out);
        return;
    }
    if let Some(choice) = state.effect_choice() {
        use crate::ecs::interrupt::EffectChoice::*;
        match choice {
            Draw(flow) => flow.actions(state, player, out),
            Search(_) => crate::search::actions(state, player, out),
            Script(strike) => strike.actions(state, player, out),
            Redirect(redirect) => redirect.actions(state, player, out),
            Damage(damage) => damage.actions(state, player, out),
            Random(prompt) => prompt.actions(player, out),
        }
        return;
    }
    if let Some((choice, chooser)) = state.realm_choice() {
        use crate::ecs::interrupt::RealmChoice::*;
        match choice {
            Flood(choice) => choice.actions(state, player, out),
            Affinity(choice) => choice.actions(player, out),
            River(look) => look.actions(player, out),
            Trap(pending) => pending.actions(player, out),
            Terraform(pending) => pending.actions(player, out),
            BuriedMagic(caster) => {
                if chooser == player {
                    crate::casting::permanent::buried_magic::offer(state, player, caster, registry, out);
                }
            }
            Archimago(copy) => copy.actions(player, out),
            Minion(prompt) => prompt.actions(player, out),
            Stealth(prompt) => prompt.actions(player, out),
            Site(prompt) => prompt.actions(player, out),
            Overflow(choice) => choice.actions(player, out),
            SummonSites(choice) => choice.actions(player, out),
        }
        return;
    }
    if let Some(decision) = state.catalog_decision() {
        decision.actions(player, out);
        return;
    }
    if let Some(decision) = state.entry_decision() {
        decision.actions(player, out);
        return;
    }
    if let Some(order) = &state.vault_order {
        order.actions(player, out);
        return;
    }
    if let Some(draw) = &state.declared_draw {
        draw.actions(player, out);
        return;
    }
    if let Some(pact) = &state.pact {
        pact.actions(player, out);
        return;
    }
    if let Some(flow) = &state.death_flow {
        flow.actions(player, out);
        return;
    }
    if let Some(decision) = state.board_decision() {
        decision.actions(player, out);
        return;
    }
    if let Some(choice) = state.resolution_decision() {
        choice.actions(player, out);
        return;
    }
    if let Some((reaction, _)) = state.reaction() {
        use crate::ecs::interrupt::Reaction;
        match reaction {
            Reaction::Wind(wind) => wind.offer(player, out),
            Reaction::Cast(cast) => cast.actions(state, player, out),
            Reaction::Wish(wish) => wish.actions(player, out),
            Reaction::Combat => crate::combat::response_actions(state, player, out),
        }
        return;
    }
    if let Some(triggers) = &state.end_triggers {
        triggers.actions(state, player, out);
        return;
    }
    if let Some(triggers) = &state.start_triggers {
        triggers.actions(state, player, out);
        return;
    }
    if matches!(state.site_follow_up, Some(SiteFollowUp::ChooseRubble { .. })) {
        if player == state.active_player {
            site_play::offer_rubble(state, out);
        }
        return;
    }

    if state.phase == Phase::Mulligan {
        if !state.players[player as usize].kept_hand {
            out.push(Action::KeepHand);
            let count = state.players[player as usize].hand.len() as u8;
            for first in 0..count {
                out.push(Action::Mulligan { count: 1, indices: [first, 0, 0] });
                for second in (0..count).filter(|&index| index != first) {
                    out.push(Action::Mulligan { count: 2, indices: [first, second, 0] });
                    for third in (0..count).filter(|&index| index != first && index != second) {
                        out.push(Action::Mulligan { count: 3, indices: [first, second, third] });
                    }
                }
            }
        }
        return;
    }

    if player != state.active_player {
        return;
    }

    if state.phase == Phase::Start {
        if state.turn == 1 {
            offer_home_sites(state, player, out);
            return;
        }
        out.push(Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        });
        if !state.has_no_atlas(player) {
            out.push(Action::DrawChoice {
                deck: DeckChoice::Atlas,
            });
        }
        return;
    }

    if matches!(scope, Scope::DirectCombat) {
        offer_movement(state, player, registry, state.terrain_masks(), true, out);
        return;
    }

    let p = &state.players[player as usize];
    let mana = crate::casting::costs::budget(state, player);
    let th = state.thresholds_of(player);
    let terrain = state.terrain_masks();

    // 1. Avatar site play / draw
    if let Some(av) = state.avatar_of(player) {
        offer_avatar(state, player, av, out);
    }

    // 2. Cast cards from hand (deduped by CardId)
    let mut seen_hand = SmallVec::<[CardId; 16]>::new();
    let mut minion_casts = None;
    let alternate_cost_bearers = crate::casting::permanent::alternate_cost_bearers(state, player);
    for (idx, &physical) in p.hand.iter().enumerate() {
        // Distinct cards can provide the same spell. Keep their costs and destinations distinct.
        let card = crate::catalog::equipment_rules::hand_spell(state, player, physical);
        let def = card.def();
        if !alternate_cost_bearers.is_empty() && def.cast_type() == CardType::Minion && !p.hand[..idx].contains(&card) {
            crate::casting::permanent::offer_alternate_hand(
                state, player, crate::engine::CastSource::Hand(idx), card, &alternate_cost_bearers, out,
            );
        }
        let threshold_met = th.meets(def.thresholds);
        if def.card_type == CardType::Site || crate::generated_effects::is_combat_spell(card)
            || seen_hand.contains(&physical)
            || (!threshold_met
                && !crate::casting::minion::can_waive_threshold(state, player, card)
                && !crate::catalog::artifacts_avatars::player_has_any_mix_threshold_bypass(
                    state, player, def,
                ))
        {
            continue;
        }
        seen_hand.push(physical);

        match def.cast_type() {
            CardType::Minion => {
                if state.remaining_unit_slots() != 0 {
                    crate::casting::permanent::offer_artifact_casters(
                        state, player, card, idx, registry, out,
                    );
                    let casts = minion_casts.get_or_insert_with(|| {
                        crate::casting::minion::HandCasts::new(state, player, &terrain, mana, th)
                    });
                    casts.offer(idx, card, out);
                }
            }
            CardType::Artifact | CardType::Aura => {
                crate::casting::permanent::offer_hand(state, player, card, idx, out);
            }
            CardType::Magic => {
                if !crate::casting::costs::declarable(state, player, card, Some(idx), None) {
                    continue;
                }
                crate::casting::permanent::offer_artifact_casters(state, player, card, idx, registry, out);
                let spec = crate::catalog::magic::target_spec(card);
                let dispel = crate::unit_magic::uses_static_dispel(card, registry);
                if threshold_met {
                    crate::casting::site_spellcaster::offer(state, player, card, idx, registry, out);
                }
                for caster in &state.units {
                    if caster.controller != player || caster.is_disabled() || caster.silenced
                        || (!threshold_met && !crate::catalog::artifacts_avatars::mix_ignores_threshold(state, caster.id, def))
                        || !crate::unit_magic::has_cast_permission(state, caster, card, spec)
                        || !crate::casting::costs::declarable(state, player, card, Some(idx), Some(caster.id))
                    {
                        continue;
                    }
                    // Keep compact actions for ordinary casts. An explicit origin, a
                    // swap or a larger hand index requires the full declaration.
                    let explicit = (caster.footprint.is_some() || spec == TargetSpec::Swap)
                        && !crate::combat::projectile::is_projectile_spell(card);
                    let Some(hand_idx) = u8::try_from(idx).ok().filter(|_| !explicit) else {
                        crate::casting::permanent::offer_magic(
                            state, player, crate::casting::permanent::PrivateSpell { caster: caster.id, owner: player, card },
                            crate::engine::CastSource::Hand(idx), registry, out,
                        );
                        continue;
                    };
                    if crate::generated_effects::life_difference_cost(card) {
                        let action = Action::CastMagic {
                            hand_idx, caster_id: caster.id, target_sq: None, target_unit: None,
                        };
                        let request = crate::unit_magic::MagicRequest::from_action(caster.id, action);
                        if crate::unit_magic::PreparedMagic::new(state, player, card, request).is_ok() {
                            out.push(action);
                        }
                        continue;
                    }
                    let price = crate::courts::cast_price(
                        state, player, def, Loc { sq: caster.sq, region: caster.region }, Some(caster),
                    );
                    if mana < price.fixed() { continue; }
                    if spec == TargetSpec::Displace {
                        if !caster.marked_for_death {
                            crate::engine::DisplaceTarget::choices(
                                card, state, caster.id, player, Loc { sq: caster.sq, region: caster.region },
                                |target| out.push(Action::CastSpell {
                                    source: crate::engine::CastSource::Hand(idx),
                                    caster_id: caster.id,
                                    target: crate::engine::CastTarget::Displace(target),
                                }),
                            );
                        }
                    } else if spec.geometry_is_immediate(state, caster, card) {
                        crate::movement::spell::offer(state, player, spec, terrain, |choice| {
                            out.push(Action::CastSpell {
                                source: CastSource::Hand(idx),
                                caster_id: caster.id,
                                target: CastTarget::Movement(choice),
                            });
                        });
                    } else if crate::generated_effects::declares_x(card) {
                        if let Some(max_x) = price.max_variable(mana) {
                            out.extend((0..=max_x).map(|x| Action::CastMagicWithX {
                                hand_idx, caster_id: caster.id, x,
                            }));
                        }
                    } else {
                        magic_targets_at_origin(state, caster, card, |target_sq, target_unit| {
                            if !dispel || crate::unit_magic::can_prepare_dispel(state, Some(player), caster.region, target_sq) {
                                out.push(Action::CastMagic { hand_idx, caster_id: caster.id, target_sq, target_unit });
                            }
                        });
                    }
                }
            }
            _ => {}
        }
    }

    crate::casting::permanent::offer_alternatives(state, player, registry, out);
    crate::unit_magic::offer_cemetery(state, player, out);
    crate::casting::permanent::inheritance::offer(state, player, out);

    // 3. Move and Attack is one action. It may omit either movement or combat.
    offer_movement(state, player, registry, terrain, false, out);

    for unit in state.units.iter().filter(|unit| unit.controller == player) {
        if let Scope::Grouped(groups) | Scope::Adaptive(groups) = &mut scope {
            groups.extend(cargo::groups(state, unit, true));
        } else {
            for group in cargo::groups(state, unit, false) {
                group.expand_passengers(out);
            }
        }
    }

    if let Scope::Adaptive(groups) = scope {
        if groups.iter().map(CargoGroup::combination_count).sum::<u64>() <= MAX_FLAT_CARGO {
            for group in groups.drain(..) {
                group.expand_passengers(out);
            }
            scope = Scope::All;
        } else {
            scope = Scope::Grouped(groups);
        }
    }

    for unit in state.units.iter().filter(|unit| unit.controller == player) {
        offer_unit(state, unit, registry, out);
    }
    crate::random::fishing_actions(state, player, out);
    if let Some(avatar) = state.avatar_of(player) {
        crate::catalog::archimago::offer(state, player, avatar, out);
    }
    crate::catalog::rolling_boulder::offer_pushes(state, player, out);

    let mut silence = None;
    for site in state.sites.iter().flatten() {
        crate::sites::activation::offer(state, player, site, &mut silence, out);
        if let Some(ability) = available_trap(state, player, site, registry) {
            crate::sites::play::trap_choices(state, site, ability, &mut |action| out.push(action));
        }
    }
    crate::catalog::site_modifiers::offer_aura_abilities(state, player, out);
    crate::catalog::site_triggers::offer_abilities(state, player, out);
    crate::catalog::hand_transform::offer(state, player, out);
    crate::ecs::animation::offer(state, player, out);
    crate::movement::constrict::offer(state, player, out);
    crate::combat::site::offer(state, player, out);
    crate::catalog::marked_document::offer(state, player, out);
    crate::catalog::minion_turn_choices::offer_abilities(state, player, out);
    crate::catalog::unit_projectiles::offer_abilities(state, player, out);
    crate::catalog::genesis_zones::offer_abilities(state, player, out);
    crate::catalog::special_actions::offer_abilities(state, player, out);
    crate::catalog::release::offer(state, player, Restraint::Binding, out);
    crate::catalog::identity_control::offer_abilities(state, player, out);
    crate::catalog::minion_drags::offer_abilities(state, player, out);
    crate::catalog::borrowed_abilities::offer_abilities(state, player, out);
    crate::abilities_layer::offer_borrowed(state, player, registry, out);
    crate::catalog::release::offer(state, player, Restraint::Cocoon, out);
    crate::catalog::minion_flights::offer_abilities(state, player, out);

    // 4. Pick up or drop any nonempty subset allowed by the basic action.
    if !state.artifacts.is_empty() {
        for artifact in &state.artifacts {
            if crate::collection::rip_available(state, player, artifact) {
                out.push(Action::ActivateAbility {
                    source_id: artifact.id,
                    ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
                });
            }
            if let Some(ability) = artifact.card.artifact_activation() {
                ability.offer(state, player, artifact, |action| out.push(action));
            }
        }
        if !matches!(scope, Scope::Grouped(_)) {
            for unit in state.units.iter().filter(|unit| unit.controller == player) {
                let (pickup, drop) = artifact_choices(state, unit);
                for (choices, picking_up) in [(pickup, true), (drop, false)] {
                    let mut slots = choices;
                    while slots != 0 {
                        out.push(cargo::artifact_action(state, unit.id, slots, picking_up));
                        slots = (slots - 1) & choices;
                    }
                }
            }
        }
    }

    for site in state.sites.iter().flatten() {
        if crate::ecs::identity::can_transform_site(state, player, site.sq) {
            out.push(Action::TransformSite { sq: site.sq });
        }
    }
    crate::catalog::mephistopheles::offer(state, player, out);
    // 5. End turn
    if !crate::catalog::minion_triggers::enforce_mandatory(state, player, out) {
        out.push(Action::EndTurn);
    } else if let Scope::Grouped(groups) = scope {
        // Compact cargo menus are actions too. They follow the same mandatory
        // window as individually enumerated pickups and drops.
        groups.clear();
    }
}

#[cfg(test)]
mod hand_tests {
    use super::*;
    use crate::cards::card_by_name;
    use crate::engine::{DeckSpec, create_game_with_first};

    #[test]
    fn large_hands_still_offer_each_site_once_per_destination() {
        let deck = DeckSpec {
            avatar: card_by_name("Sorcerer").unwrap(),
            atlas: vec![],
            spellbook: vec![],
            collection: vec![],
        };
        let mut state = create_game_with_first([deck.clone(), deck], 42, 0);
        let valley = card_by_name("Valley").unwrap();
        let hand = &mut state.players[0].hand;
        hand.clear();
        hand.extend(crate::generated_cards::CARDS.iter()
            .filter(|def| def.card_type == CardType::Site)
            .map(|def| CardId(def.id))
            .filter(|&card| card != valley)
            .take(16));
        hand.extend([valley, valley]);

        let mut offers = Vec::new();
        offer_hand_sites(&state, 0, state.avatar_of(0).unwrap(), &mut offers);
        assert!(offers.iter().any(|a| matches!(a, Action::AvatarPlaySite { hand_idx: 16, .. })));
        assert!(!offers.iter().any(|a| matches!(a, Action::AvatarPlaySite { hand_idx: 17, .. })));
    }
}
