//! Checked attachment mutations. Rule-specific carrying permissions are
//! decided by the calling rule before entering this boundary.

use crate::ecs::query::{InvariantError, View, validate_world};
use crate::ecs::world::{ArtifactId, UnitId};
use crate::state::{GameState, Unit};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnitTransport {
    AlliedMinions,
    OneAlly,
    OneWeakerAlliedMinion,
    OneAlliedMinion,
    AnyMinions,
    TomThumbOnly,
    AdjacentEnemies { weaker_only:bool, disable:bool },
    /// Hyperparasite: one minion of either side.
    OneAnyMinion,
    /// Brobdingnag Bullfrog's belly: held by an ongoing effect, never picked up or dropped.
    Belly,
    Constricted,
}

impl UnitTransport {
    pub(crate) fn of(state: &GameState, carrier: &Unit) -> Option<Self> {
        use crate::cards::Keywords;
        use crate::generated_rule_permissions::Interaction;

        // A restraint already holding a passenger survives the carrier being
        // disabled. Ordinary pickup permissions depend on its active abilities.
        if let Some(ongoing) = crate::abilities_layer::rule(state, carrier, |card| {
            if matches!(card.interaction(), Some(Interaction::ConstrictUntilUntapKill { .. })) {
                Some(Self::Constricted)
            } else {
                card.unit_transport_ongoing()
            }
        }) {
            return Some(ongoing);
        }
        if carrier.is_disabled() {
            return None;
        }
        crate::abilities_layer::active_rule(state, carrier, |card| {
            let keywords = card.def().keywords;
            if keywords.has(Keywords::CARRIES_ONE_ALLY) {
                Some(Self::OneAlly)
            } else if keywords.has(Keywords::CARRIES_ALLIED_MINIONS) {
                Some(Self::AlliedMinions)
            } else {
                card.unit_transport()
            }
        }).or_else(|| {
            (state.effective_minion_types(carrier) & crate::generated_cards::BEAST_MINION_TYPE != 0)
                .then_some(Self::TomThumbOnly)
        })
    }

    pub(crate) fn allows(self, state: &GameState, carrier: &Unit, rider: &Unit) -> bool {
        if carrier.id == rider.id {
            return false;
        }
        if self == Self::Constricted {
            return rider.constricted_by.map(std::num::NonZeroU16::get) == Some(carrier.id) && !rider.is_avatar;
        }
        if matches!(self,Self::AdjacentEnemies{..}) {
            return carrier.controller != rider.controller && !rider.is_avatar;
        }
        if matches!(self, Self::OneAnyMinion | Self::Belly) {
            return !rider.is_avatar;
        }
        if rider.card.carried_by_beast()
            && !rider.silenced
            && state.effective_minion_types(carrier) & crate::generated_cards::BEAST_MINION_TYPE != 0
        {
            return true;
        }
        if self == Self::TomThumbOnly {
            return false;
        }
        (self == Self::AnyMinions || carrier.controller == rider.controller)
            && (self == Self::OneAlly || !rider.is_avatar)
    }

    pub(crate) fn allows_in_state(self, state: &GameState, carrier: &Unit, rider: &Unit) -> bool {
        self.allows(state, carrier, rider)
            && !crate::catalog::minion_drags::monument_form(state, rider)
            && (self != Self::OneWeakerAlliedMinion
                || state.unit_power(rider) < state.unit_power(carrier))
    }

    pub(crate) fn has_room(self, state: &GameState, carrier: &Unit, incoming: u32) -> bool {
        matches!(self, Self::AlliedMinions | Self::AnyMinions | Self::AdjacentEnemies{..})
            || (incoming == 1 && state.realm.riders_of(carrier.id).next().is_none())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cargo {
    Unit(UnitId),
    Artifact(ArtifactId),
}

/// The incoming member of a Swap inherits the carrying slot of the outgoing member.
#[derive(Clone, Copy)]
pub(crate) enum SwapCarrier {
    Unit(u16),
    Cage(u16),
    None,
}

impl SwapCarrier {
    pub(crate) fn for_unit(unit: &Unit) -> Self {
        if let Some(cage) = unit.cage() {
            Self::Cage(cage)
        } else {
            Self::for_bearer(unit.carried_by)
        }
    }

    pub(crate) fn for_bearer(bearer: Option<u16>) -> Self {
        bearer.map_or(Self::None, Self::Unit)
    }

    pub(crate) fn attach_unit(self, state: &mut GameState, index: usize) {
        let unit = state.units[index];
        let row = &mut state.units[index];
        row.carried_by = None;
        row.cage_prison = None;
        row.cage_disabled = false;
        match self {
            Self::Unit(id) => {
                if let Some(slot) = state.unit_index(id) {
                    let bearer = &state.units[slot];
                    if UnitTransport::of(state, bearer).is_some_and(|rule| {
                        rule.allows(state, bearer, &unit) && rule.has_room(state, bearer, 1)
                    })
                        && super::geometry::units_share_location(state, &unit, bearer)
                    {
                        state.units[index].carried_by = Some(id);
                    }
                }
            }
            Self::Cage(id) => {
                if crate::catalog::cage::shares_location(state, id, &unit) {
                    state.units[index].cage_prison = std::num::NonZeroU16::new(id);
                    state.units[index].tapped = true;
                }
            }
            Self::None => {}
        }
    }

    pub(crate) fn attach_artifact(self, state: &mut GameState, index: usize) {
        let artifact = state.artifacts[index];
        state.artifacts[index].carried_by = None;
        if let Self::Unit(id) = self
            && !artifact.card.def().is_monument
            && !artifact
                .card
                .def()
                .keywords
                .has(crate::cards::Keywords::AUTOMATON)
            && let Some(slot) = state.unit_index(id)
        {
            let carrier = state.units[slot];
            if super::geometry::holds_artifact(state, &carrier, (artifact.sq, artifact.region)) {
                state.artifacts[index].carried_by = Some(id);
                state.realm.set_bearer_controller(index, carrier.controller);
            }
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum AttachmentFault {
    InvalidWorld(InvariantError),
    MissingCargo(Cargo),
    MissingCarrier(UnitId),
    DifferentLocation(Cargo, UnitId),
    NotCarriedBy(Cargo, UnitId),
    Cycle(UnitId),
    InvalidSelection,
}

/// Set a cargo row's parent. Dropping preserves its location.
pub fn set_carrier(
    world: &mut GameState,
    cargo: Cargo,
    carrier: Option<UnitId>,
) -> Result<(), AttachmentFault> {
    let view = View::new(world);
    validate_world(view).map_err(AttachmentFault::InvalidWorld)?;
    validate_link(view, cargo, carrier)?;

    let parent = carrier.map(u16::from);
    match cargo {
        Cargo::Unit(id) => {
            let index = world.unit_index(id.into()).expect("validated cargo");
            world.units[index].carried_by = parent;
        }
        Cargo::Artifact(id) => {
            let row = world
                .artifacts
                .iter_mut()
                .find(|row| row.id == u16::from(id))
                .expect("validated cargo");
            row.carried_by = parent;
        }
    }
    world.refresh_ongoing_effects();
    Ok(())
}

fn validate_link(
    view: View<'_>,
    cargo: Cargo,
    carrier: Option<UnitId>,
) -> Result<(), AttachmentFault> {
    let location = match cargo {
        Cargo::Unit(id) => view.unit(id).map(|row| (row.sq, row.region)),
        Cargo::Artifact(id) => view.artifact(id).map(|row| (row.sq, row.region)),
    }
    .ok_or(AttachmentFault::MissingCargo(cargo))?;

    if let Some(id) = carrier {
        let parent = view.unit(id).ok_or(AttachmentFault::MissingCarrier(id))?;
        if let Cargo::Unit(child) = cargo
            && view.unit(child).is_some_and(|unit| unit.cage().is_some())
        {
            return Err(AttachmentFault::InvalidSelection);
        }
        let shares_location = match cargo {
            Cargo::Artifact(_) => view.holds_artifact(parent, location),
            Cargo::Unit(child) => view.units_share_location(view.unit(child).expect("validated child"), parent),
        };
        if !shares_location {
            return Err(AttachmentFault::DifferentLocation(cargo, id));
        }
        if let Cargo::Unit(child) = cargo {
            let mut ancestor = Some(u16::from(id));
            while let Some(handle) = ancestor {
                if handle == u16::from(child) {
                    return Err(AttachmentFault::Cycle(child));
                }
                // The graph preflight already checked these handles and
                // acyclicity, so the parent walk is bounded by live units.
                let handle = UnitId::try_from(handle).expect("validated parent");
                ancestor = view.unit(handle).expect("validated parent").carried_by;
            }
        }
    }

    Ok(())
}

/// The rule validates the choice before planning. Keep the world borrowed
/// through commit so the selection cannot be reused after row compaction.
pub(crate) struct CargoPlan<'a> {
    world: &'a mut GameState,
    carrier: usize,
    artifacts: u16,
    units: u64,
    picking_up: bool,
}

impl CargoPlan<'_> {
    pub(crate) fn commit(self) {
        apply_cargo(
            self.world,
            self.carrier,
            self.artifacts,
            self.units,
            self.picking_up,
        );
        self.world.refresh_ongoing_effects();
        debug_assert_eq!(validate_world(View::new(self.world)), Ok(()));
    }
}

pub(crate) fn plan_cargo(
    world: &mut GameState,
    carrier_index: usize,
    artifacts: u16,
    units: u64,
    picking_up: bool,
) -> Result<CargoPlan<'_>, AttachmentFault> {
    let view = View::new(world);
    validate_world(view).map_err(AttachmentFault::InvalidWorld)?;
    let id = world
        .units
        .get(carrier_index)
        .ok_or(AttachmentFault::InvalidSelection)?
        .id;
    let carrier = UnitId::try_from(id).expect("validated carrier ID");
    if u32::from(artifacts) >> world.artifacts.len() != 0 || units >> world.units.len() != 0 {
        return Err(AttachmentFault::InvalidSelection);
    }
    let parent = picking_up.then_some(carrier);
    if picking_up && units != 0 {
        let row = &world.units[carrier_index];
        let permission = UnitTransport::of(world, row).ok_or(AttachmentFault::InvalidSelection)?;
        if !permission.has_room(world, row, units.count_ones())
            || world.units.iter().enumerate().any(|(index, rider)| {
                units & (1 << index) != 0 && !permission.allows_in_state(world, row, rider)
            })
        {
            return Err(AttachmentFault::InvalidSelection);
        }
    }
    // On pickup all assignments use the same parent and that parent's own
    // edge is never changed. Each ancestry check therefore stays valid for
    // the entire batch. Drop only removes edges.
    for (index, row) in world.units.iter().enumerate() {
        if units & (1 << index) != 0 {
            let cargo = Cargo::Unit(row.id.try_into().expect("validated unit ID"));
            validate_link(view, cargo, parent)?;
            if !picking_up && row.carried_by != Some(id) {
                return Err(AttachmentFault::NotCarriedBy(cargo, carrier));
            }
        }
    }
    for (index, row) in world.artifacts.iter().enumerate() {
        if artifacts & (1 << index) != 0 {
            let cargo = Cargo::Artifact(row.id.try_into().expect("validated artifact ID"));
            validate_link(view, cargo, parent)?;
            if !picking_up && row.carried_by != Some(id) {
                return Err(AttachmentFault::NotCarriedBy(cargo, carrier));
            }
        }
    }
    Ok(CargoPlan {
        world,
        carrier: carrier_index,
        artifacts,
        units,
        picking_up,
    })
}

/// Publish a checked cargo choice. The caller settles location effects
/// and Deathrites after the edges, control and action flags are all visible.
fn apply_cargo(
    state: &mut GameState,
    carrier: usize,
    artifacts: u16,
    units: u64,
    picking_up: bool,
) {
    let unit = state.units[carrier];
    let parent = picking_up.then_some(unit.id);
    if units != 0 {
        for (slot, rider) in state.units.iter_mut().enumerate() {
            if units & (1 << slot) != 0 {
                rider.carried_by = parent;
            }
        }
    }
    for slot in 0..state.artifacts.len() {
        if artifacts & (1 << slot) != 0 {
            state.artifacts[slot].carried_by = parent;
            if picking_up {
                state.realm.set_bearer_controller(slot, unit.controller);
            }
        }
    }
    state.units[carrier].turn_actions |= if picking_up {
        Unit::PICKED_UP
    } else {
        Unit::DROPPED
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::card_by_name;
    use crate::effects::summon_token_at;
    use crate::engine::{DeckSpec, create_game_with_first};
    use crate::grid::Region;

    #[test]
    fn attach_and_drop_preserve_location_and_refuse_cycles() {
        let deck = || DeckSpec {
            avatar: card_by_name("Sorcerer").unwrap(),
            spellbook: vec![],
            atlas: vec![],
            collection: vec![],
        };
        let mut world = create_game_with_first([deck(), deck()], 1, 0);
        let mut spawn = |square| {
            let raw = summon_token_at(&mut world, "Skeleton", 0, square, Region::Surface).unwrap();
            UnitId::try_from(raw).unwrap()
        };
        let [parent, child, distant] = [spawn(3), spawn(3), spawn(4)];
        set_carrier(&mut world, Cargo::Unit(child), Some(parent)).unwrap();
        let before = format!("{world:?}");
        assert_eq!(
            set_carrier(&mut world, Cargo::Unit(parent), Some(child)),
            Err(AttachmentFault::Cycle(parent))
        );
        assert_eq!(
            set_carrier(&mut world, Cargo::Unit(child), Some(distant)),
            Err(AttachmentFault::DifferentLocation(
                Cargo::Unit(child),
                distant
            ))
        );
        assert_eq!(format!("{world:?}"), before);
        assert_eq!(View::new(&world).riders(parent).count(), 1);
        set_carrier(&mut world, Cargo::Unit(child), None).unwrap();
        let view = View::new(&world);
        assert_eq!(view.riders(parent).count(), 0);
        assert_eq!(view.unit(child).unwrap().sq, 3);
    }

    #[test]
    fn later_invalid_link_refuses_the_batch_before_writing_an_earlier_link() {
        use crate::state::Artifact;

        let deck = || DeckSpec {
            avatar: card_by_name("Sorcerer").unwrap(),
            spellbook: vec![],
            atlas: vec![],
            collection: vec![],
        };
        let mut world = create_game_with_first([deck(), deck()], 1, 0);
        let parent = summon_token_at(&mut world, "Beast of Burden", 0, 3, Region::Surface).unwrap();
        let rider = summon_token_at(&mut world, "Skeleton", 0, 3, Region::Surface).unwrap();
        let artifact = world.alloc_id();
        world.artifacts.push(Artifact {
            id: artifact,
            card: card_by_name("Bull Whip").unwrap(),
            owner: 1,
            controller: 1,
            sq: 4,
            region: Region::Surface,
            carried_by: None,
            tapped: false,
            facing: 0,
        });
        let parent_slot = world.unit_index(parent).unwrap();
        let parent = UnitId::try_from(parent).unwrap();
        let rider_slot = world.unit_index(rider).unwrap();
        let expected = Cargo::Artifact(ArtifactId::try_from(artifact).unwrap());
        let before = format!("{world:?}");
        assert!(matches!(
            plan_cargo(&mut world, parent_slot, 1, 1 << rider_slot, true),
            Err(AttachmentFault::DifferentLocation(cargo, carrier))
                if cargo == expected && carrier == parent
        ));
        assert_eq!(format!("{world:?}"), before);
    }
}
