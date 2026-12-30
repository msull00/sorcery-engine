//! Compact alternatives to the exhaustive local cargo actions.
use super::{Action, artifact_choices, unit_cargo_choices};
use crate::ecs::attachment::UnitTransport;
use crate::state::{GameState, Unit};

/// Ordinary offers in engine order and the cargo groups available alongside them.
/// Only use these with the original position. Hosted replies still use session indices.
#[derive(Default)]
pub struct GroupedActions<'a> {
    /// All non-cargo actions, including unrelated abilities on carriers.
    pub actions: Vec<Action>,
    /// At most one pickup and one drop group per carrier.
    pub cargo: Vec<CargoGroup<'a>>,
}

/// One simultaneous selection from a borrowed position. Public inputs are live IDs.
/// The corresponding storage masks are valid only until the next mutation.
pub struct CargoGroup<'a> {
    state: &'a GameState,
    carrier: u16,
    pickup: bool,
    artifacts: u16,
    passengers: u64,
    single: bool,
}

impl CargoGroup<'_> {
    /// Number of distinct nonempty legal loads, without enumerating them.
    pub fn combination_count(&self) -> u64 {
        let riders = if self.single {
            1 + u64::from(self.passengers.count_ones())
        } else {
            1 << self.passengers.count_ones()
        };
        (riders << self.artifacts.count_ones()) - 1
    }

    pub(crate) fn policy_candidates(&self, out: &mut Vec<Action>) {
        let mut items = self.artifacts;
        while items != 0 {
            out.push(artifact_action(
                self.state,
                self.carrier,
                items.isolate_lowest_one(),
                self.pickup,
            ));
            items &= items - 1;
        }
        let mut riders = self.passengers;
        while riders != 0 {
            let rider = riders.isolate_lowest_one();
            out.push(self.passenger_action(0, rider));
            if self.single && self.artifacts != 0 {
                out.push(self.passenger_action(self.artifacts, rider));
            }
            riders &= riders - 1;
        }
        if self.artifacts.count_ones() > 1 {
            out.push(artifact_action(
                self.state,
                self.carrier,
                self.artifacts,
                self.pickup,
            ));
        }
        if !self.single
            && self.passengers != 0
            && (self.passengers.count_ones() > 1 || self.artifacts != 0)
        {
            out.push(self.passenger_action(self.artifacts, self.passengers));
        }
    }

    /// Live ID of the carrier.
    pub fn carrier(&self) -> u16 {
        self.carrier
    }

    /// True for pickup, false for drop.
    pub fn is_pickup(&self) -> bool {
        self.pickup
    }

    /// Maximum number of eligible passengers selectable together.
    pub fn passenger_limit(&self) -> usize {
        if self.single {
            1
        } else {
            self.passengers.count_ones() as usize
        }
    }

    /// Eligible artifact IDs in board storage order.
    pub fn artifacts(&self) -> impl Iterator<Item = u16> + '_ {
        self.state
            .artifacts
            .iter()
            .enumerate()
            .filter_map(|(i, a)| (self.artifacts & (1 << i) != 0).then_some(a.id))
    }

    /// Eligible passenger IDs in board storage order.
    pub fn passengers(&self) -> impl Iterator<Item = u16> + '_ {
        self.state
            .units
            .iter()
            .enumerate()
            .filter_map(|(i, u)| (self.passengers & (1 << i) != 0).then_some(u.id))
    }

    /// Build one offered action without enumerating subsets. Rejects empty,
    /// duplicate, ineligible and over-capacity selections. Apply immediately
    /// to the position that issued this group, as with other local offers.
    pub fn select(&self, artifacts: &[u16], passengers: &[u16]) -> Option<Action> {
        if (artifacts.is_empty() && passengers.is_empty())
            || artifacts.len() > self.artifacts.count_ones() as usize
            || passengers.len() > self.passenger_limit()
        {
            return None;
        }
        let mut slots = 0u16;
        for &id in artifacts {
            let bit = 1 << self.state.artifacts.iter().position(|a| a.id == id)?;
            if self.artifacts & bit == 0 || slots & bit != 0 {
                return None;
            }
            slots |= bit;
        }
        let mut units = 0u64;
        for &id in passengers {
            let bit = 1 << self.state.unit_index(id)?;
            if self.passengers & bit == 0 || units & bit != 0 {
                return None;
            }
            units |= bit;
        }
        Some(if units == 0 {
            artifact_action(self.state, self.carrier, slots, self.pickup)
        } else {
            self.passenger_action(slots, units)
        })
    }

    fn passenger_action(&self, artifacts: u16, units: u64) -> Action {
        let unit_id = self.carrier;
        if self.pickup {
            Action::PickUpCargo {
                unit_id,
                artifacts,
                units,
            }
        } else {
            Action::DropCargo {
                unit_id,
                artifacts,
                units,
            }
        }
    }

    // Preserve the historical order of submasks, including ascending singleton riders.
    pub(super) fn expand_passengers(&self, out: &mut Vec<Action>) {
        let mut remaining = self.passengers;
        while remaining != 0 {
            let units = if self.single {
                1 << remaining.trailing_zeros()
            } else {
                remaining
            };
            let mut artifacts = self.artifacts;
            loop {
                out.push(self.passenger_action(artifacts, units));
                if artifacts == 0 {
                    break;
                }
                artifacts = (artifacts - 1) & self.artifacts;
            }
            remaining = if self.single {
                remaining & (remaining - 1)
            } else {
                (remaining - 1) & self.passengers
            };
        }
    }
}

pub(super) fn groups<'a>(
    state: &'a GameState,
    unit: &Unit,
    include_artifact_only: bool,
) -> impl Iterator<Item = CargoGroup<'a>> + use<'a> {
    let (take, drop) = unit_cargo_choices(state, unit);
    // Exhaustive expansion emits artifact-only subsets later in the action order.
    let (take_items, drop_items) = if include_artifact_only || take | drop != 0 {
        artifact_choices(state, unit)
    } else {
        (0, 0)
    };
    let single =
        take != 0 && UnitTransport::of(state, unit).is_some_and(|rule| !rule.has_room(state, unit, 2));
    let carrier = unit.id;
    [(take, take_items, true), (drop, drop_items, false)]
        .into_iter()
        .filter_map(move |(passengers, artifacts, pickup)| {
            (passengers != 0 || (include_artifact_only && artifacts != 0)).then_some(CargoGroup {
                state,
                carrier,
                pickup,
                artifacts,
                passengers,
                single: pickup && single,
            })
        })
}

pub(super) fn artifact_action(state: &GameState, unit_id: u16, slots: u16, pickup: bool) -> Action {
    if slots.is_power_of_two() {
        let artifact_id = state.artifacts[slots.trailing_zeros() as usize].id;
        if pickup {
            Action::PickUp {
                unit_id,
                artifact_id,
            }
        } else {
            Action::Drop {
                unit_id,
                artifact_id,
            }
        }
    } else if pickup {
        Action::PickUpArtifacts { unit_id, slots }
    } else {
        Action::DropArtifacts { unit_id, slots }
    }
}
