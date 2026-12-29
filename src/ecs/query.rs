//! Raw rows and current rule characteristics over the same world.

use crate::cards::Keywords;
pub use super::layers::BoardEvaluation;

use crate::ecs::world::{ArtifactId, AuraId, Location, Square, UnitId};
use crate::state::{Artifact, Aura, GameState, Site, Unit};

/// Whether a Magic spell can pull a target into a neighbouring void.
pub fn is_void_pull(card: crate::cards::CardId) -> bool {
    matches!(card.immediate_magic_rule(),
        Some(crate::catalog::immediate_magic::ImmediateMagicRule::SubmergeOrPullToVoid))
}

/// A read at a settled boundary. Re-query after each mutation or interruption.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EffectiveUnit {
    pub controller: crate::state::PlayerId,
    pub disabled: bool,
    /// Current type mask. Prefer [Self::matches_tribes] for named filters.
    pub minion_types: u32,
    pub keywords: Keywords,
    pub attack: i16,
    pub defence: i16,
    pub protected_from_magic: bool,
    pub cannot_be_modified: bool,
}

impl EffectiveUnit {
    /// Test the current minion types after continuous effects. Combine named
    /// groups with `|` (either), `&` (both) or `!` (none of the group).
    ///
    /// ```
    /// use sorcery_engine::{ecs::query::EffectiveUnit, tribes::{Mortal, Undead}};
    /// fn is_undead_mortal(unit: &EffectiveUnit) -> bool {
    ///     unit.matches_tribes(Mortal & Undead)
    /// }
    /// ```
    pub fn matches_tribes(&self, types: impl Into<crate::tribes::Filter>) -> bool {
        types.into().accepts(self.minion_types)
    }
}

#[derive(Clone, Copy)]
pub struct View<'a> {
    state: &'a GameState,
}

impl<'a> View<'a> {
    pub fn new(state: &'a GameState) -> Self {
        Self { state }
    }

    /// Squares with an active grant for casting minions into the void.
    /// Individual cards still have to pass normal casting checks.
    pub fn void_cast_anchors(self, player: crate::state::PlayerId) -> u32 {
        crate::catalog::special_actions::dreamer_voids(self.state, player)
    }

    pub fn unit(self, id: UnitId) -> Option<&'a Unit> {
        let id = u16::from(id);
        self.state.units.iter().find(|row| row.id == id)
    }

    /// Current range of a ranged strike, including equipment and site effects.
    /// Zero means no range. Check legal offers for timing and activation costs.
    pub fn ranged_range(self, id: UnitId) -> Option<u8> {
        self.unit(id).map(|unit| crate::combat::projectile::ranged_range(self.state, unit))
    }

    pub fn effective_unit(self, id: UnitId) -> Option<EffectiveUnit> {
        let row = self.unit(id)?;
        let (attack, defence) = self.state.effective_stats(row);
        Some(EffectiveUnit {
            controller: row.controller,
            disabled: row.is_disabled(),
            minion_types: self.state.effective_minion_types(row),
            keywords: self.state.unit_keywords(row),
            attack,
            defence,
            protected_from_magic: self.state.unit_protected_from_magic(row),
            cannot_be_modified: self.state.unit_cannot_be_modified(row),
        })
    }

    pub fn artifact(self, id: ArtifactId) -> Option<&'a Artifact> {
        let id = u16::from(id);
        self.state.artifacts.iter().find(|row| row.id == id)
    }

    pub(crate) fn holds_artifact(self, carrier: &Unit, location: (u8, crate::grid::Region)) -> bool {
        super::geometry::holds_artifact(self.state, carrier, location)
    }

    pub(crate) fn units_share_location(self, first: &Unit, second: &Unit) -> bool {
        super::geometry::units_share_location(self.state, first, second)
    }

    pub fn aura(self, id: AuraId) -> Option<&'a Aura> {
        let id = u16::from(id);
        self.state.auras.iter().find(|row| row.id == id)
    }

    pub fn site(self, square: Square) -> Option<&'a Site> {
        self.state.sites[usize::from(u8::from(square))].as_ref()
    }

    pub fn units_at(self, location: Location) -> impl Iterator<Item = &'a Unit> {
        let at = crate::grid::Loc { sq: location.square.into(), region: location.region };
        self.state
            .units
            .iter()
            .filter(move |row| crate::ecs::geometry::occupies(self.state, row, at))
    }

    pub fn riders(self, id: UnitId) -> impl Iterator<Item = &'a Unit> {
        self.state.realm.riders_of(id.into())
    }

    pub fn carried_artifacts(self, id: UnitId) -> impl Iterator<Item = &'a Artifact> {
        self.state.realm.equipment_of(id.into())
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum InvariantError {
    Bounds(crate::ecs::world::OutOfBounds),
    DuplicateId(u16),
    InvalidAnimation(u16),
    MissingCarrier { entity: u16, carrier: u16 },
    CarrierLocation { entity: u16, carrier: u16 },
    CageLocation { unit: u16, cage: u16 },
    AttachmentCycle(u16),
    SiteIndex { index: u8, row: u8 },
    Avatar(u8),
}

impl From<crate::ecs::world::OutOfBounds> for InvariantError {
    fn from(value: crate::ecs::world::OutOfBounds) -> Self {
        Self::Bounds(value)
    }
}

/// Validate the ordered backing rows and attachment graph at a stable boundary.
pub fn validate_world(view: View<'_>) -> Result<(), InvariantError> {
    use crate::ecs::world::{CatalogId, EntityId, Mask, Player};
    use crate::state::Phase;
    use smallvec::SmallVec;

    let state = view.state;
    Player::try_from(state.active_player)?;
    Player::try_from(state.first_player)?;
    if let Some(winner) = state.winner {
        Player::try_from(winner)?;
    }

    if let Some(excess) = state.animated_artifacts.get(state.artifacts.remaining_capacity()) {
        return Err(InvariantError::InvalidAnimation(excess.artifact.id));
    }

    let mut seen = SmallVec::<[u16; 64]>::new();
    let mut greatest_id = 0;
    for entity in state.realm.entities() {
        use super::world::Entity;
        let id = entity.id();
        let card = entity.card();
        let controller = match entity {
            Entity::Unit(u) => u.controller,
            Entity::Artifact(a) => a.controller,
            Entity::Aura(a) => a.controller,
        };
        EntityId::try_from(id)?;
        CatalogId::try_from(card)?;
        Player::try_from(controller)?;
        if id > greatest_id {
            greatest_id = id;
        } else if seen.contains(&id) {
            return Err(InvariantError::DuplicateId(id));
        }
        seen.push(id);
    }
    for (index, aura) in state.auras.iter().enumerate() {
        Mask::try_from(aura.sq_mask)?;
        Player::try_from(aura.owner)?;
        Player::try_from(aura.controller)?;
        if let Some((controller, _)) = aura.mesmerism {
            Player::try_from(controller)?;
        }
        if let Some(mask) = aura.animation {
            let unit = view.unit(UnitId::try_from(aura.id)?)
                .ok_or(InvariantError::InvalidAnimation(aura.id))?;
            if !(1..=3).contains(&mask)
                || unit.card != aura.card
                || unit.owner != aura.owner
                || unit.copied_from != aura.copied_from
                || super::geometry::occupied_squares(unit) != aura.sq_mask
                || state.auras[..index].iter().any(|other| other.id == aura.id)
            {
                return Err(InvariantError::InvalidAnimation(aura.id));
            }
        }
    }
    for (index, site) in state.sites.iter().enumerate() {
        if let Some(site) = site {
            if usize::from(site.sq) != index {
                return Err(InvariantError::SiteIndex {
                    index: index as u8,
                    row: site.sq,
                });
            }
            Player::try_from(site.owner)?;
            Player::try_from(site.controller)?;
            for card in [Some(site.card), site.face_down, site.copy_card]
                .into_iter()
                .flatten()
            {
                CatalogId::try_from(card)?;
            }
        }
    }

    let units = state
        .units
        .iter()
        .map(|row| (row.id, row.owner, row.sq, row.region, row.carried_by, Some(row)));
    let artifacts = state
        .artifacts
        .iter()
        .map(|row| (row.id, row.owner, row.sq, row.region, row.carried_by, None));
    for (id, owner, square, region, parent, rider) in units.chain(artifacts) {
        Player::try_from(owner)?;
        Square::try_from(square)?;
        if let Some(parent) = parent {
            let carrier =
                view.unit(UnitId::try_from(parent)?)
                    .ok_or(InvariantError::MissingCarrier {
                        entity: id,
                        carrier: parent,
                    })?;
            let shares_location = if let Some(rider) = rider {
                view.units_share_location(rider, carrier)
            } else {
                view.holds_artifact(carrier, (square, region))
            };
            if !shares_location {
                return Err(InvariantError::CarrierLocation {
                    entity: id,
                    carrier: parent,
                });
            }
        }
    }

    for row in &state.units {
        CatalogId::try_from(row.physical_card())?;
        if let Some(cage) = row.cage()
            && (row.is_avatar || row.carried_by.is_some() || !crate::catalog::cage::location(state, cage).is_some_and(|at| view.holds_artifact(row, at)))
        {
            return Err(InvariantError::CageLocation { unit: row.id, cage });
        }
        let mut parent = row.carried_by;
        for _ in 0..state.units.len() {
            let Some(id) = parent else { break };
            if id == row.id {
                return Err(InvariantError::AttachmentCycle(row.id));
            }
            parent = view
                .unit(UnitId::try_from(id)?)
                .and_then(|unit| unit.carried_by);
        }
        if parent.is_some() {
            return Err(InvariantError::AttachmentCycle(row.id));
        }
    }

    if state.phase != Phase::Over {
        for (index, player) in state.players.iter().enumerate() {
            let exists = view
                .unit(UnitId::try_from(player.avatar_unit_id)?)
                .is_some_and(|row| row.is_avatar && usize::from(row.controller) == index);
            if !exists {
                return Err(InvariantError::Avatar(index as u8));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::card_by_name;
    use crate::ecs::world::{EntityId, Mask, Player};
    use crate::effects::summon_token_at;
    use crate::engine::{DeckSpec, create_game_with_first};
    use crate::grid::Region;

    fn realm(seed: u32) -> GameState {
        let deck = || DeckSpec {
            avatar: card_by_name("Sorcerer").unwrap(),
            atlas: vec![],
            spellbook: vec![],
            collection: vec![],
        };
        create_game_with_first([deck(), deck()], seed, 0)
    }

    #[test]
    fn primitives_reject_out_of_bounds_values() {
        assert!(Player::try_from(2).is_err());
        assert!(Square::try_from(20).is_err());
        assert!(Mask::try_from(1 << 20).is_err());
        assert!(EntityId::try_from(0).is_err());
        assert_eq!(u16::from(EntityId::try_from(u16::MAX).unwrap()), u16::MAX);
    }

    #[test]
    fn validation_reports_missing_and_cyclic_carriers() {
        let mut state = realm(1);
        assert_eq!(validate_world(View::new(&state)), Ok(()));
        let id = state.units[0].id;
        state.units[0].carried_by = Some(u16::MAX);
        assert_eq!(
            validate_world(View::new(&state)),
            Err(InvariantError::MissingCarrier {
                entity: id,
                carrier: u16::MAX
            }),
        );
        state.units[0].carried_by = Some(id);
        assert_eq!(
            validate_world(View::new(&state)),
            Err(InvariantError::AttachmentCycle(id))
        );
    }

    #[test]
    fn validation_rejects_duplicate_ids_after_rows_are_reordered() {
        let mut state = realm(1);
        let sq = state.units[0].sq;
        let newest = summon_token_at(&mut state, "Skeleton", 0, sq, Region::Surface).unwrap();
        state.units.swap(0, 2);
        assert_eq!(validate_world(View::new(&state)), Ok(()));
        state.units[2].id = newest;
        assert_eq!(
            validate_world(View::new(&state)),
            Err(InvariantError::DuplicateId(newest))
        );
    }

    #[test]
    fn view_tracks_ordered_rows_after_swap_removal_and_cloning() {
        let mut state = realm(1);
        let sq = state.units[0].sq;
        let region = state.units[0].region;
        let location = Location {
            square: Square::try_from(sq).unwrap(),
            region,
        };
        let removed = summon_token_at(&mut state, "Skeleton", 0, sq, region).unwrap();
        let removed_slot = state.unit_index(removed).unwrap();
        let removed = UnitId::try_from(removed).unwrap();
        let last = summon_token_at(&mut state, "Skeleton", 0, sq, region).unwrap();
        let last = UnitId::try_from(last).unwrap();
        state.remove_unit(removed_slot);

        let clone = state.clone();
        let mut overwritten = realm(2);
        overwritten.clone_from(&state);
        for branch in [&state, &clone, &overwritten] {
            let view = View::new(branch);
            assert!(view.unit(removed).is_none());
            assert_eq!(branch.unit_index(last.into()), Some(removed_slot));
            assert_eq!(view.unit(last).unwrap().id, branch.units[removed_slot].id);
            assert!(validate_world(view).is_ok());
            let observed: Vec<_> = view.units_at(location).map(|unit| unit.id).collect();
            let expected: Vec<_> = branch
                .units
                .iter()
                .filter(|unit| unit.sq == sq && unit.region == region)
                .map(|unit| unit.id)
                .collect();
            assert_eq!(observed, expected);
        }
    }
}
