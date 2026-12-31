use crate::cards::Keywords;
use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, NewEntity, remove_artifact_at, spawn_one};
use crate::state::{Artifact, GameState, Unit};

pub(crate) fn on_entry(state: &mut GameState, unit: Unit) {
    if state.remaining_artifact_slots() == 0 || state.next_id == 0 || !state.unit_keywords(&unit).has(Keywords::LANCE) {
        return;
    }
    let (card, count) = unit.card.lance_grant();
    for _ in 0..count {
        if state.remaining_artifact_slots() == 0 {
            break;
        }
        let _ = spawn_one(state, NewEntity::Artifact(Artifact {
            id: 0,
            card,
            owner: unit.controller,
            controller: unit.controller,
            sq: unit.sq,
            region: unit.region,
            carried_by: Some(unit.id),
            tapped: false,
            facing: 0,
        }));
    }
}

fn active(state: &GameState, artifact: &Artifact, bearer: u16) -> bool {
    artifact.carried_by == Some(bearer)
        && matches!(
            artifact.card.artifact_ability(),
            Some(crate::sites::rules::ArtifactAbility::BreakOnFirstStrike { .. })
        )
        && !state.artifact_silenced_by_acid_rain(artifact)
}

/// The bearer's active Lances, oldest first. A strike refers to them by position.
pub(crate) fn bonuses(state: &GameState, bearer: u16) -> impl Iterator<Item = (&Artifact, i16)> {
    let mut lances: smallvec::SmallVec<[_; 4]> = state
        .artifacts
        .iter()
        .filter_map(move |artifact| {
            if artifact.carried_by == Some(bearer)
                && !state.artifact_silenced_by_acid_rain(artifact)
                && let Some(crate::sites::rules::ArtifactAbility::BreakOnFirstStrike { damage }) =
                    artifact.card.artifact_ability()
            {
                Some((artifact, damage))
            } else {
                None
            }
        })
        .collect();
    lances.sort_unstable_by_key(|(artifact, _)| artifact.id);
    lances.into_iter()
}

pub(crate) fn bonus(state: &GameState, bearer: u16) -> i16 {
    bonuses(state, bearer).map(|(_, damage)| damage).sum()
}

pub(crate) fn carries(state: &GameState, bearer: u16) -> bool {
    state.artifacts.iter().any(|artifact| is_lance_of(artifact, bearer))
}

fn is_lance_of(artifact: &Artifact, bearer: u16) -> bool {
    artifact.carried_by == Some(bearer)
        && matches!(artifact.card.artifact_ability(), Some(crate::sites::rules::ArtifactAbility::BreakOnFirstStrike { .. }))
}

/// Remove the Lances of a minion whose own triggers haven't resolved yet.
pub(crate) fn take_back(state: &mut GameState, bearer: u16) {
    for index in (0..state.artifacts.len()).rev() {
        if is_lance_of(&state.artifacts[index], bearer) {
            remove_artifact_at(state, index, ArtifactDestination::Gone, ArtifactOrder::KeepOrder)
                .expect("a lance has no destination pile");
        }
    }
}

pub(crate) fn break_after_strike(state: &mut GameState, bearer: u16) {
    for index in (0..state.artifacts.len()).rev() {
        if active(state, &state.artifacts[index], bearer) {
            remove_artifact_at(state, index, ArtifactDestination::Cemetery, ArtifactOrder::KeepOrder)
                .expect("a broken lance fits in its owner's cemetery");
        }
    }
}
