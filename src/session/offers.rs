//! Adapt engine-only positions to detached choices. Only the host retains replies.
use crate::engine::Activation;
use crate::engine::PullApartSource;
use super::*;
use crate::ecs::observation::policy_from_offers;

/// Additional requests indexed by [Choice::Special]. Positions in engine storage
/// are private. The server retains the matching action for each choice.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub enum SpecialChoice {
    /// Pick up or drop this group together. Both lists contain live IDs.
    Cargo {
        /// Acting unit ID.
        carrier: u16,
        /// True for pickup and false for drop.
        pickup: bool,
        /// Sorted artifact IDs.
        artifacts: Vec<u16>,
        /// Sorted passenger IDs.
        units: Vec<u16>,
    },
    /// Commit to using this source before learning its atlas destinations.
    CommitAtlas {
        /// Activating unit ID. The next decision is restricted to its placements or reveal.
        source: u16,
    },
}

#[derive(Clone, Copy)]
pub(super) enum Reply {
    Apply(Action),
    Commit(u16),
}

fn cargo(
    state: &GameState,
    carrier: u16,
    pickup: bool,
    artifacts: u16,
    units: u64,
) -> SpecialChoice {
    fn ids(mut bits: u64, id: impl Fn(usize) -> u16) -> Vec<u16> {
        let mut result = Vec::with_capacity(bits.count_ones() as usize);
        while bits != 0 {
            result.push(id(bits.trailing_zeros() as usize));
            bits &= bits - 1;
        }
        result.sort_unstable();
        result
    }
    SpecialChoice::Cargo {
        carrier,
        pickup,
        artifacts: ids(artifacts.into(), |i| state.artifacts[i].id),
        units: ids(units, |i| state.units[i].id),
    }
}

pub(super) fn commit_reveals_atlas(state: &GameState, source: u16) -> bool {
    let Some(index) = state.unit_index(source) else {
        return false;
    };
    let card = state.units[index].card;
    card.plays_only_from_atlas()
        || card.genesis_zone_rule()
            == Some(crate::catalog::genesis_zones::GenesisZoneRule::TapPlayTopSiteMoveLoseAbility)
}

fn atlas_source(state: &GameState, player: u8, action: Action) -> Option<u16> {
    match action {
        Action::AvatarPlayAtlasSite { .. }
        | Action::PlaySiteCopy { hand_idx: None, .. }
        | Action::PullApart { source: PullApartSource::Site { hand_idx: None, .. }, .. } => Some(state.avatar_of(player)?.id),
        Action::ActivateAbility { source_id, ability: Activation::RevealAtlas } => Some(source_id),
        Action::ActivateAbility { source_id, ability: Activation::PlayAtlas { .. } | Activation::PlayAtlasInRift { .. } } if !state.has_pending_response() => Some(source_id),
        _ => None,
    }
}

impl Session {
    pub(super) fn project_decision(&self, viewer: Player, seat: Player) -> Decision {
        let state = &self.state;
        let player = u8::from(seat);
        let mut actions = state.actions(viewer.into());
        let mut mapped = Vec::new();
        let mut extra = smallvec::SmallVec::<[Action; 2]>::new();
        let mut committed = smallvec::SmallVec::<[Action; 2]>::new();
        let hidden = state.players[usize::from(player)]
            .revealed_atlas_top()
            .is_none();
        for &action in &actions {
            if let Some(source) = atlas_source(state, player, action) {
                if self.atlas == Some(source) {
                    committed.push(action);
                } else if hidden
                    && !mapped
                        .iter()
                        .any(|(_, reply)| matches!(reply,Reply::Commit(id) if *id==source))
                {
                    mapped.push((SpecialChoice::CommitAtlas { source }, Reply::Commit(source)));
                } else if !hidden {
                    extra.push(action);
                }
                continue;
            }
            let option = match action {
                Action::PickUpArtifacts { unit_id, slots }
                | Action::DropArtifacts { unit_id, slots } => cargo(
                    state,
                    unit_id,
                    matches!(action, Action::PickUpArtifacts { .. }),
                    slots,
                    0,
                ),
                Action::PickUpCargo {
                    unit_id,
                    artifacts,
                    units,
                }
                | Action::DropCargo {
                    unit_id,
                    artifacts,
                    units,
                } => cargo(
                    state,
                    unit_id,
                    matches!(action, Action::PickUpCargo { .. }),
                    artifacts,
                    units,
                ),
                // Main and opening site plays already went through the policy
                // validator. A suspended genesis prompt has its own legal list.
                Action::AvatarDrawSite
                | Action::AvatarPlaySite { .. }
                | Action::PlaySiteCopy {
                    hand_idx: Some(_), ..
                }
                | Action::PullApart { source: PullApartSource::Site { hand_idx: Some(_), .. }, .. } if state.has_pending_response() => {
                    extra.push(action);
                    continue;
                }
                _ => continue,
            };
            mapped.push((option, Reply::Apply(action)));
        }
        if self.atlas.is_some() {
            actions.clear();
            mapped.clear();
            extra = committed;
        }
        let mut stolen = Vec::new();
        let mut view = policy_from_offers(state, viewer, &*crate::RULES, actions, Some(&mut stolen));
        for action in extra {
            if !view.visible_choices.contains(&action) {
                view.visible_choices.push(action);
            }
        }
        if let Some(controlled) = &mut view.controlled
            && controlled.viewer == seat
        {
            controlled.visible_choices.clone_from(&view.visible_choices);
        }
        let (special, replies) = mapped.into_iter().unzip();
        Decision {
            identity: self.identity.clone(),
            revision: self.revision,
            seat,
            view,
            special,
            replies,
            stolen: stolen.into_boxed_slice(),
        }
    }
}

impl Session {
    /// Audit a current request against the full legal action list.
    ///
    /// This diagnostic repeats expansion and scans reply mappings. Results may
    /// contain hidden information. Never send them or their count to a client.
    /// A blind atlas commitment represents all its destinations until the next
    /// decision. After commitment only that source is eligible.
    pub fn unrepresented_actions(&self, request: &Decision) -> Result<Vec<Action>, SubmitError> {
        if request.revision != self.revision || !Arc::ptr_eq(&request.identity, &self.identity) {
            return Err(SubmitError::Stale);
        }
        let mut offers = self.state.actions(request.view.viewer.into());
        offers.retain(|&action| {
            let source = atlas_source(&self.state, request.seat.into(), action);
            if self.atlas.is_some() && self.atlas != source {
                return false;
            }
            !request.view.visible_choices.contains(&action)
                && !request.stolen.contains(&action)
                && !request.replies.iter().any(|reply| match reply {
                    Reply::Apply(a) => *a == action,
                    Reply::Commit(id) => source == Some(*id),
                })
        });
        Ok(offers)
    }
}

/// Host-only validation failure. Do not forward private coverage diagnostics to clients.
#[derive(Debug, PartialEq, Eq)]
pub enum ProjectionError {
    /// An expired decision or a decision from another session.
    Stale,
    /// A decision with no reply available.
    NoChoices,
    /// Some legal actions lack a public reply mapping.
    Incomplete {
        /// Number of missing mappings, for host diagnostics only.
        missing: usize,
    },
}

impl std::fmt::Display for ProjectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stale => f.write_str("stale decision"),
            Self::NoChoices => f.write_str("decision has no choices"),
            Self::Incomplete { missing } => write!(f, "{missing} legal actions lack a reply mapping"),
        }
    }
}

impl std::error::Error for ProjectionError {}

impl Session {
    /// Verify the current request has choices and covers all eligible legal actions.
    /// Repeats expansion. Use [Self::unrepresented_actions] for the private list.
    pub fn check_projection(&self, request: &Decision) -> Result<(), ProjectionError> {
        let missing = self.unrepresented_actions(request)
            .map_err(|_| ProjectionError::Stale)?.len();
        if !request.has_choices() {
            Err(ProjectionError::NoChoices)
        } else if missing > 0 {
            Err(ProjectionError::Incomplete { missing })
        } else {
            Ok(())
        }
    }
}
