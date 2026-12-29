//! Fast, zero-string-lookup legal action enumeration for sorcery-engine.

mod order;
pub(crate) mod registered;
pub(crate) mod types;
pub use types::*;

use crate::generated_rule_permissions::SitePlacement;
use crate::cards::{CardId, CardType, Keywords};
use crate::combat::{can_move_or_attack, attack_targets};
use crate::effects::{NoopRegistry, ScriptRegistry, TargetSpec, TrapAbility};
use crate::grid::{Loc, NUM_SQUARES, Region, adjacent_mask, bit, nearby_mask};
use crate::movement::{offer_free_routes, offer_paths};
use crate::sites::play::{self as site_play, SiteFollowUp};
use crate::stackvec::StackVec;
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
    if spec.needs_explicit_choices() {
        spec.magic_choices(state, caster, spell, add);
        return;
    }
    let origin = Loc { sq: caster.sq, region: caster.region };
    let regions = geometry::regions_at(state, origin);
    let shares_region = |at| regions & geometry::regions_at(state, at) != 0;
    match spec {
        TargetSpec::Unit | TargetSpec::EnemyUnit | TargetSpec::AllyUnit => {
            for unit in &state.units {
                let allied = unit.controller == caster.controller;
                if (spec == TargetSpec::AllyUnit && !allied)
                    || (spec == TargetSpec::EnemyUnit && allied)
                    || !state.can_see_unit(caster, unit)
                    // "An ally" isn't a target, so "can't be targeted by magic" doesn't stop the choice.
                    || (spec == TargetSpec::AllyUnit && state.unit_protected_from_non_unit(unit))
                    || (spec != TargetSpec::AllyUnit
                        && (state.unit_protected_from_magic(unit) || unit.protected_from_card(spell)))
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
                        .is_none_or(|index| state.can_see_unit(caster, &state.units[index]))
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
        matches!(self, Self::EvilMinion | Self::UnitInRegion | Self::NearbyUnit | Self::NearbyMinion | Self::CasterOrAlliedWard | Self::Smite | Self::LocationWithinTwoSteps | Self::WaterSite | Self::LandSite | Self::MinionOrArtifact | Self::RandomUnitAtLocation | Self::Boil | Self::Extinguish | Self::NearbySite | Self::Sleep | Self::Incinerate | Self::CastIntoExile | Self::Bless | Self::AlliedSite | Self::SiteWithinTwoSteps | Self::AdjacentMinion | Self::NearbyAlliedUndead | Self::MortalMinion | Self::AnyMinion | Self::WoundedMinion | Self::AllyMinion | Self::CemeteryMinion | Self::NearbyArtifactOrDisabledMinion | Self::MinionAtCaster | Self::OtherMinion { .. } | Self::Teleport | Self::FireHarpoons | Self::EnemyMinion | Self::EvilAllyUnit | Self::IntoTheAbyss | Self::AnyAvatar | Self::Opponent | Self::PlayerAvatar | Self::Telekinesis | Self::TrialByWater | Self::Slide | Self::SacrificeUndead | Self::Duel | Self::NearbyEvilMinion | Self::AnySite | Self::PushLocation(_) | Self::GroupLocation(_) | Self::MoverWithTappedVictim)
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
            Self::EvilMinion => {
                for unit in &state.units {
                    if !unit.is_avatar && state.treats_as_evil(unit, caster.controller)
                        // Begone! chooses without targeting, so Stealth and "can't be targeted" don't stop it.
                        && !state.unit_protected_from_non_unit(unit)
                    {
                        add(None, Some(unit.id));
                    }
                }
            }
            Self::UnitInRegion | Self::NearbyUnit | Self::NearbyMinion | Self::Smite => {
                let smite = self == Self::Smite;
                for unit in &state.units {
                    let unit_strikes = smite
                        && (unit.is_avatar || !state.treats_as_evil(unit, caster.controller));
                    if (!smite || unit.controller != caster.controller)
                        && (self != Self::NearbyMinion || !unit.is_avatar)
                        && (if self == Self::UnitInRegion {
                            crate::ecs::geometry::shares_region(state, Loc { sq: caster.sq, region: caster.region }, unit)
                        } else {
                            crate::ecs::geometry::in_proximity(state, caster, unit, !smite)
                        })
                        && state.can_see_unit(caster, unit)
                        && (unit_strikes || !state.unit_protected_from_magic(unit))
                        && !unit.protected_from_card(spell)
                    {
                        add(self.unit_square_is_optional().then_some(unit.sq), Some(unit.id));
                    }
                }
            }
            Self::CasterOrAlliedWard => {
                add(None, None);
                for unit in &state.units {
                    if unit.controller == caster.controller && unit.ward {
                        add(None, Some(unit.id));
                    }
                }
                for site in state.sites.iter().flatten() {
                    if site.controller == caster.controller && site.ward {
                        add(Some(site.sq), None);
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
                crate::catalog::magic::magic_choices(self, state, caster, add);
            }
            Self::Bless
            | Self::AlliedSite
            | Self::SiteWithinTwoSteps
            | Self::AdjacentMinion
            | Self::NearbyAlliedUndead
            | Self::MortalMinion
            | Self::AnyMinion
            | Self::WoundedMinion
            | Self::AllyMinion
            | Self::CemeteryMinion
            | Self::NearbyArtifactOrDisabledMinion
            | Self::MinionAtCaster
            | Self::OtherMinion { .. }
            | Self::Teleport => {
                crate::catalog::targeted_magic::magic_choices(self, state, caster, add);
            }
            Self::FireHarpoons
            | Self::EnemyMinion
            | Self::EvilAllyUnit
            | Self::IntoTheAbyss
            | Self::AnyAvatar
            | Self::Opponent
            | Self::PlayerAvatar
            | Self::Telekinesis
            | Self::TrialByWater => {
                crate::catalog::immediate_magic::magic_choices(self, state, caster, spell, add);
            }
            Self::Slide => crate::catalog::damage_allocation::magic_choices(self, state, caster, add),
            Self::SacrificeUndead => crate::catalog::unit_projectiles::magic_choices(state, caster, add),
            Self::Duel => crate::catalog::special_actions::magic_choices(self, state, caster, spell, add),
            Self::NearbyEvilMinion => crate::catalog::zone_choices::magic_choices(state, caster, add),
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
    let terrain = state.terrain_masks();
    let region = match from.region {
        Region::Surface => terrain.land | terrain.water,
        Region::Void => terrain.void,
        Region::Underground => terrain.land,
        Region::Underwater => terrain.water,
    };
    let mut steps = adjacent_mask(from.sq, terrain.wrap) & region;
    let mut locations = bit(from.sq) | steps;
    while steps != 0 {
        let sq = steps.trailing_zeros() as u8;
        steps &= steps - 1;
        locations |= adjacent_mask(sq, terrain.wrap) & region;
    }
    locations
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
    let terrain = state.terrain_masks();
    let neighbors = |sq| {
        if keywords.has(Keywords::AIRBORNE) {
            nearby_mask(sq, terrain.wrap) & !bit(sq)
        } else {
            adjacent_mask(sq, terrain.wrap)
        }
    };
    let sited = terrain.land | terrain.water;
    let legal_steps = neighbors(source.sq) & sited;
    let mut frontier = 0;
    for unit in &state.units {
        if !unit.is_avatar && unit.region == source.region && state.treats_as_evil(unit, source.controller) {
            frontier |= bit(unit.sq);
        }
    }
    if frontier & bit(source.sq) != 0 {
        return;
    }
    // Search outward from all Evil locations at once. The first intersection
    // with legal steps contains exactly the starts of the shortest routes.
    let mut seen = frontier;
    while frontier != 0 {
        let mut steps = frontier & legal_steps;
        if steps != 0 {
            while steps != 0 {
                let sq = steps.trailing_zeros() as u8;
                steps &= steps - 1;
                add(Some(sq), None);
            }
            return;
        }
        let mut next = 0;
        while frontier != 0 {
            let sq = frontier.trailing_zeros() as u8;
            frontier &= frontier - 1;
            next |= neighbors(sq);
        }
        frontier = next & sited & !seen;
        seen |= frontier;
    }
}

pub(crate) fn artifact_choices(state: &GameState, unit: &Unit) -> (u16, u16) {
    if unit.is_disabled() || state.artifacts.is_empty() {
        return (0, 0);
    }
    let flags = unit.card.def().keywords;
    let can_pick_up = unit.turn_actions & Unit::PICKED_UP == 0;
    let banned = state.artifact_carrying_bans();
    let can_drop = unit.turn_actions & (Unit::DROPPED | Unit::INTERACTED) == 0
        && (unit.silenced || !flags.has(Keywords::UNIT_CANT_DROP));
    let steal_limit = match unit.card.equipment_permission() {
        Some(crate::generated_rule_permissions::EquipmentPermission::PickUpCarried {maximum_cost}) if !unit.silenced => Some(maximum_cost),
        _ => None,
    };
    let (mut pickup, mut drop) = (0, 0);
    for (slot, artifact) in state.artifacts.iter().enumerate() {
        let card = artifact.card.def();
        if artifact.carried_by == Some(unit.id) {
            if can_drop
                && (!card.keywords.has(Keywords::CANT_DROP)
                    || state.artifact_silenced_by_acid_rain(artifact))
                && !crate::catalog::equipment_rules::artifact_blocks_drop(state, artifact)
                && !crate::catalog::sites_auras::cursed_iron_blocks_drop(state, artifact)
            {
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
    let Some(permission) = crate::ecs::attachment::UnitTransport::of(carrier) else {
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
            && (unit.silenced || unit.is_disabled()
                || !unit.card.def().keywords.has(Keywords::IMMUNE_TO_FORCED_MOVEMENT))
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
    if player >= 2 || (state.turn_controlled && player != state.action_player()) {
        out.clear();
        return;
    }
    let seat = if state.turn_controlled { state.action_seat() } else { player };
    expand_for_seat(state, seat, registry, out);
}

pub(crate) fn expand_for_seat<R: ScriptRegistry>(
    state: &GameState, player: PlayerId, registry: &R, out: &mut Vec<Action>,
) {
    expand_without_priority(state, player, registry, out, false);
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
        expand_actions_into_with(state, player, registry, &mut out);
    } else {
        expand_without_priority(state, player, registry, &mut out, true);
    }
    out.retain(|a| matches!(a, Action::AttackUnit { .. } | Action::AttackUnitAt { .. }
        | Action::AttackSite { .. } | Action::MoveUnit { .. } | Action::MoveAndAttack { .. }));
    out
}

fn offer_hand_sites(state: &GameState, player: PlayerId, av: &crate::state::Unit, out: &mut Vec<Action>) {
    let legal_sites = site_play::avatar_site_mask(state, player);
    let mut seen_site = StackVec::<CardId, 16>::new();
    for (idx, &card) in state.players[player as usize].hand.iter().enumerate() {
        if card.def().card_type != CardType::Site || seen_site.contains(&card) {
            continue;
        }
        seen_site.push(card);
        if site_play::is_mirror(card) {
            site_play::offer_mirror_plays(state, player, av, Some(idx as u8), legal_sites, out);
            continue;
        }
        if card.placement() == Some(SitePlacement::OpenRift) {
            site_play::offer_rift_plays(state, player, av, Some(idx as u8), out);
        }
        let mut squares = site_play::hand_site_squares(state, player, av, card, legal_sites);
        while squares != 0 {
            let sq = squares.trailing_zeros() as u8;
            squares &= squares - 1;
            out.push(Action::AvatarPlaySite { hand_idx: idx as u8, sq });
        }
    }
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

/// Routes listed for a minion that Moves Freely or is under Blaze, besides the shortest one to each location.
const FREE_ROUTES: usize = 200;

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
        let range = state.movement_range(unit);
        let mut masks = state.reachable_by(unit, terrain, range);
        let free_steps = range > 0 && crate::catalog::minion_restrictions::has_free_steps(unit);
        if free_steps {
            masks = [0; 4];
            offer_free_routes(state, unit, terrain, range, 0, &mut |_, at| masks[at.region as usize] |= bit(at.sq));
        }
        let may_trigger_submerge = unit.card.movement_rules().contains(&crate::movement::MovementRule::DragOnSubmerge)
            && !unit.silenced
            && masks[Region::Underwater as usize] != 0
            && (start.region == Region::Surface || masks[Region::Surface as usize] != 0);
        let burning = range > 1 && crate::catalog::forced_travel::burning(state, unit.id);
        let path_matters = burning || ((range > 1 || free_steps)
            && (may_trigger_submerge
                || (movement_hooks | crate::catalog::druid::damaging_sites(state, unit)) & masks.iter().fold(bit(start.sq), |all, squares| all | squares) != 0))
            || crate::catalog::artifacts_avatars::undead_in_arcade_row(state, unit)
            || crate::catalog::site_triggers::updraft_ridge_in(
                state, unit, bit(start.sq) | masks[Region::Surface as usize],
            );
        if path_matters {
            if direct_only { continue; }
            // Every route of a blazing flier would be hundreds of thousands of offers.
            if free_steps || burning {
                offer_free_routes(state, unit, terrain, range, FREE_ROUTES, &mut |path, _| {
                    out.push(Action::MoveByPath { unit_id: unit.id, path, attack: None });
                });
                continue;
            }
            offer_paths(state, unit, terrain, range, &mut |path, _| {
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
                if dest == start || sq as usize >= NUM_SQUARES {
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

fn expand_without_priority<R: ScriptRegistry>(
    state: &GameState, player: PlayerId, registry: &R, out: &mut Vec<Action>, direct_only: bool,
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

    if direct_only {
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
    let mut seen_hand = StackVec::<CardId, 16>::new();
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
                        crate::casting::minion::HandCasts::new(state, player, &terrain, mana)
                    });
                    casts.offer(idx, card, out);
                }
            }
            CardType::Artifact | CardType::Aura => {
                crate::casting::permanent::offer_hand(state, player, card, idx, out);
            }
            CardType::Magic => {
                if !crate::casting::costs::declarable(state, player, card, Some(idx)) {
                    continue;
                }
                crate::casting::permanent::offer_artifact_casters(state, player, card, idx, registry, out);
                let spec = crate::catalog::magic::target_spec(card);
                let dispel = crate::unit_magic::uses_static_dispel(card, registry);
                if threshold_met && let Ok(hand_idx) = u8::try_from(idx) {
                    crate::casting::site_spellcaster::offer(state, player, card, hand_idx, registry, out);
                }
                for caster in &state.units {
                    if caster.controller != player || caster.is_disabled() || caster.silenced
                        || (!threshold_met && !crate::catalog::artifacts_avatars::mix_ignores_threshold(state, caster.id, def))
                        || !crate::unit_magic::has_cast_permission(state, caster, card, spec)
                    {
                        continue;
                    }
                    if (caster.footprint.is_some() || spec == TargetSpec::Swap) && !crate::combat::projectile::is_projectile_spell(card) {
                        crate::casting::permanent::offer_magic(
                            state, player, crate::casting::permanent::PrivateSpell { caster: caster.id, owner: player, card },
                            crate::engine::CastSource::Hand(idx), registry, out,
                        );
                        continue;
                    }
                    if crate::generated_effects::life_difference_cost(card) {
                        let Ok(hand_idx) = u8::try_from(idx) else { continue };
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
                    } else if matches!(spec, TargetSpec::WaterLine | TargetSpec::CardinalDirection | TargetSpec::SquareRotation) {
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
                                hand_idx: idx as u8, caster_id: caster.id, x,
                            }));
                        }
                    } else {
                        magic_targets_at_origin(state, caster, card, |target_sq, target_unit| {
                            if !dispel || crate::unit_magic::can_prepare_dispel(state, Some(player), caster.region, target_sq) {
                                out.push(Action::CastMagic { hand_idx: idx as u8, caster_id: caster.id, target_sq, target_unit });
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
        let (take_units, drop_units) = unit_cargo_choices(state, unit);
        if take_units | drop_units == 0 {
            continue;
        }
        let (take_artifacts, drop_artifacts) = artifact_choices(state, unit);
        let unit_id = unit.id;
        for (unit_choices, artifact_choices, picking_up) in [
            (take_units, take_artifacts, true),
            (drop_units, drop_artifacts, false),
        ] {
            // The candidate mask contains individually legal riders. Combine
            // their bits only if the same capacity check used at commit permits it.
            let single = picking_up && crate::ecs::attachment::UnitTransport::of(unit)
                .is_some_and(|rule| !rule.has_room(state, unit, 2));
            let mut units = unit_choices;
            while units != 0 {
                let selected = if single { 1 << units.trailing_zeros() } else { units };
                let mut artifacts = artifact_choices;
                loop {
                    out.push(if picking_up {
                        Action::PickUpCargo { unit_id, artifacts, units: selected }
                    } else {
                        Action::DropCargo { unit_id, artifacts, units: selected }
                    });
                    if artifacts == 0 {
                        break;
                    }
                    artifacts = (artifacts - 1) & artifact_choices;
                }
                units = if single { units & (units - 1) } else { (units - 1) & unit_choices };
            }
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

    for site in state.sites.iter().flatten() {
        crate::sites::activation::offer(state, player, site, out);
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
        for unit in state.units.iter().filter(|unit| unit.controller == player) {
            let (pickup, drop) = artifact_choices(state, unit);
            let unit_id = unit.id;
            for (choices, picking_up) in [(pickup, true), (drop, false)] {
                let mut slots = choices;
                while slots != 0 {
                    let action = if slots.is_power_of_two() {
                        let artifact_id = state.artifacts[slots.trailing_zeros() as usize].id;
                        if picking_up { Action::PickUp { unit_id, artifact_id } }
                        else { Action::Drop { unit_id, artifact_id } }
                    } else if picking_up {
                        Action::PickUpArtifacts { unit_id, slots }
                    } else {
                        Action::DropArtifacts { unit_id, slots }
                    };
                    out.push(action);
                    slots = (slots - 1) & choices;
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
    }
}
