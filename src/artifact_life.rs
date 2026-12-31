//! Artifact triggers that change Avatar life.

use crate::cards::CardId;
use crate::ecs::site_genesis::Occurrence;
use crate::effects::{HookKind, TraceHit, gain_life_from_artifact, lose_life_to_artifact, lose_life_to_site};
use crate::grid::{Loc, nearby_mask};
use crate::state::{Artifact, GameState, PlayerId, Site, Unit};

fn occupied_site(state: &GameState, artifact: Artifact) -> Option<Site> {
    state.sites[artifact.sq as usize].filter(|site| !site.is_rubble)
}

pub(crate) fn granted_upkeep(state: &GameState, artifact: Artifact) -> Option<Occurrence> {
    if artifact.card.site_upkeep().is_none()
        || state.artifact_silenced_by_acid_rain(&artifact)
    {
        return None;
    }
    occupied_site(state, artifact)
        .filter(|site| {
            site.controller == state.active_player
                && !crate::sites::rules::site_is_fixed(state, site)
                && !crate::courts::site_is_disabled(state, site)
        })
        .map(Into::into)
}

pub(crate) fn resolve_upkeep<const TRACE: bool>(
    state: &mut GameState,
    source: Occurrence, grant:CardId,
    trace: &mut Vec<TraceHit>,
) {
    let Some(site) = source.find(state).filter(|site| !site.is_rubble) else {
        return;
    };
    let player = state.active_player;
    if TRACE {
        trace.push(TraceHit {
            card: site.card,
            controller: player,
            hook_kind: HookKind::StartOfTurn,
        });
    }
    if let Some(crate::generated_rule_permissions::SiteUpkeep::LoseLifeGainMana { loss, mana }) =
        grant.site_upkeep()
    {
        // The site has the ability, though the Obelisk grants it.
        lose_life_to_site(state, player, loss);
        crate::catalog::site_modifiers::gain_site_mana(state, &site, player, mana);
    }
}

pub(crate) use crate::generated_rule_permissions::Liability;
impl Liability {
    pub(crate) fn of(card: CardId) -> Option<Self> {
        card.artifact_liability()
    }

    pub(crate) fn scheduler(self, state: &GameState, artifact: Artifact) -> Option<PlayerId> {
        if state.artifact_silenced_by_acid_rain(&artifact) {
            return None;
        }
        let controller = state.artifact_controller(&artifact);
        let active = state.active_player;
        match self {
            Self::SiteControllerUnspent {..} => occupied_site(state, artifact)
                .filter(|site| site.controller == active)
                .map(|_| controller.unwrap_or(artifact.owner)),
            Self::ControllerLoss {..} => controller.filter(|player| *player == active),
        }
    }

    pub(crate) fn resolve(self, state: &mut GameState, artifact: Artifact, controller: PlayerId) {
        match self {
            Self::SiteControllerUnspent {loss_per_mana} => {
                if let Some(site) = occupied_site(state, artifact)
                    && site.controller == state.active_player
                {
                    let unspent = state.available_mana(site.controller).min(i16::MAX as u16);
                    lose_life_to_artifact(state, site.controller, (unspent as i16).saturating_mul(loss_per_mana));
                }
            }
            Self::ControllerLoss {life} => lose_life_to_artifact(state, controller, life),
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct ArtifactDeath {
    pub(crate) artifact_id: u16,
    pub(crate) victim_id: u16,
    pub(crate) controller: PlayerId,
    card: CardId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct DeathLifeRule {
    pub(crate) heal_controller: bool,
    pub(crate) amount: i16,
}

impl ArtifactDeath {
    pub(crate) fn capture(state: &GameState, victim: Unit) -> impl Iterator<Item = Self> + '_ {
        state.artifacts.iter().filter_map(move |artifact| {
            if artifact.card.death_life_rule().is_none()
                || state.artifact_silenced_by_acid_rain(artifact)
            {
                return None;
            }
            let controller = state.artifact_controller(artifact)?;
            let at = Loc {
                sq: artifact.sq,
                region: artifact.region,
            };
            let area = nearby_mask(at.sq, state.edges_connected());
            crate::ecs::geometry::overlaps_area(state, &victim, at, area).then_some(Self {
                artifact_id: artifact.id,
                victim_id: victim.id,
                controller,
                card: artifact.card,
            })
        })
    }

    pub(crate) fn resolve<const TRACE: bool>(
        self,
        state: &mut GameState,
        trace: &mut Vec<TraceHit>,
    ) {
        if !state
            .artifacts
            .iter()
            .any(|artifact| artifact.id == self.artifact_id)
        {
            return;
        }
        let Some(rule) = self.card.death_life_rule() else {
            return;
        };
        if rule.heal_controller {
            gain_life_from_artifact(state, self.controller, rule.amount);
        } else {
            lose_life_to_artifact(state, 1 - self.controller, rule.amount);
        }
        if TRACE {
            trace.push(TraceHit {
                card: self.card,
                controller: self.controller,
                hook_kind: HookKind::ArtifactDeathTrigger {
                    artifact_id: self.artifact_id,
                    victim_id: self.victim_id,
                },
            });
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Egg {
    pub life_delta: i16,
}

impl Egg {
    pub(crate) fn of(card: CardId) -> Option<Self> {
        card.egg_rule()
    }

    pub(crate) fn resolve(self, state: &mut GameState, artifact: Artifact) {
        let Some(site) = state.sites[artifact.sq as usize].filter(|site| !site.is_rubble) else {
            return;
        };
        if self.life_delta > 0 {
            gain_life_from_artifact(state, site.controller, self.life_delta);
        } else if self.life_delta < 0 {
            lose_life_to_artifact(state, site.controller, self.life_delta.saturating_neg());
        }
    }
}
