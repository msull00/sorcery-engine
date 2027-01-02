//! One printed activation supplies both the action domain and its resolution.
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, Activation};
use crate::state::{Artifact, GameState, PlayerId};
use crate::{
    catalog::artifacts_avatars as relics, catalog::collection_access as collection,
    catalog::equipment_rules as equipment, catalog::forced_travel as travel,
};

#[derive(Clone, Copy)]
pub(crate) enum Ability {
    Relic(Relic),
    Equipment(Equipment),
    Collection { exceptional: bool },
    DragShot,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Relic {
    ManaOrBanish,
    DestroyStructure,
    Weapon(crate::generated_rule_permissions::Weapon),
    DrawAndTakeDamage,
    Discount { elements: u8, amount: u16 },
    GrantSpellcaster,
}

#[derive(Clone, Copy)]
pub(crate) enum Equipment {
    BanishToSummon(crate::cards::CardId),
    StoreSacrifice,
    Purify,
    PiercingThrow { damage:i16, strike_first:bool },
    TeleportAndKill,
    ControlHere,
    LaunchDeadMinion,
    LaunchDiscard,
}

/// Who has an artifact's ability, and so who activates it (Codex, Interact).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Holder {
    /// The artifact's own ability, such as "Sacrifice Mix Aer".
    Itself,
    /// "Bearer has" or "bearer may".
    Bearer,
    /// "Units here have". The action names the unit that uses it.
    UnitHere,
    /// The artifact's own ability, paid for with "Tap bearer and another ally here".
    Crew,
}

pub(crate) struct WeaponDamage {
    pub ctx: EffectCtx,
    pub hits: Vec<(u16, i16)>,
}

/// Sacrifice removes the item immediately. The physical card stays out of
/// both piles while the player decides whether to cast from a collection.
pub(crate) fn sacrifice(state: &mut GameState, artifact: Artifact) -> Result<(), &'static str> {
    use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, remove_artifact_at};
    let slot = state.artifacts.iter().position(|row| row.id == artifact.id).ok_or("missing artifact")?;
    let paid = (!state.artifact_is_token(&artifact))
        .then(|| (artifact.owner, state.artifact_physical_card(&artifact)));
    remove_artifact_at(state, slot, ArtifactDestination::Gone, ArtifactOrder::KeepOrder)
        .map_err(|_| "artifact could not be sacrificed")?;
    if let Some(card) = paid {
        state.equipment_rules.activation_sacrifices.push(card);
    }
    Ok(())
}

pub(crate) fn finish_sacrifices(state: &mut GameState) {
    while let Some((owner, card)) = state.equipment_rules.activation_sacrifices.pop() {
        state.put_resolved_card(owner, card);
    }
}

pub(crate) fn helpers<'a>(
    state: &'a GameState, player: PlayerId, bearer_id: u16, here: crate::grid::Loc,
) -> impl Iterator<Item = u16> + 'a {
    // King Arthur can separate the item's controller from its bearer.
    // "Another ally" is an ally of the controller activating the item.
    state.units.iter().filter(move |ally| {
        ally.id != bearer_id && ally.controller == player
            && state.can_pay_tap_cost(ally) && crate::ecs::geometry::occupies(state, ally, here)
    }).map(|ally| ally.id)
}

// Codex, Kill Credit. A crew shares activation credit. The artifact
// deals the damage, so neither unit lends it Lethal.
pub(crate) fn tap_crew(state: &mut GameState, bearer: u16, helper: u16) -> Result<(), &'static str> {
    for id in [bearer, helper] {
        let i = state.unit_index(id).ok_or("missing crew")?;
        state.units[i].tapped = true;
        state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(id), None);
    }
    Ok(())
}

impl Ability {
    pub(crate) fn holder(self) -> Holder {
        use crate::generated_rule_permissions::WeaponCost;
        match self {
            Self::Relic(rule) => match rule {
                Relic::ManaOrBanish | Relic::Discount { .. } | Relic::GrantSpellcaster => Holder::Itself,
                Relic::DrawAndTakeDamage => Holder::Bearer,
                Relic::DestroyStructure => Holder::UnitHere,
                Relic::Weapon(weapon) => match weapon.cost {
                    WeaponCost::OnceOnYourTurn => Holder::Bearer,
                    WeaponCost::TapBearerAndAlly => Holder::Crew,
                },
            },
            Self::Equipment(rule) => match rule {
                Equipment::BanishToSummon(_) | Equipment::StoreSacrifice => Holder::Itself,
                Equipment::Purify | Equipment::PiercingThrow { .. } | Equipment::TeleportAndKill
                | Equipment::ControlHere => Holder::Bearer,
                Equipment::LaunchDeadMinion | Equipment::LaunchDiscard => Holder::Crew,
            },
            // Silver Bullet gives its bearer the ability. Toolbox keeps its own.
            Self::Collection { exceptional } => if exceptional { Holder::Bearer } else { Holder::Itself },
            Self::DragShot => Holder::Bearer,
        }
    }

    pub(crate) fn offer(
        self,
        state: &GameState,
        player: PlayerId,
        artifact: &Artifact,
        emit: impl FnMut(Action),
    ) {
        self.visit(state, player, artifact, None, emit);
    }

    // The same rules produce an ordered menu and check a submitted choice.
    // Independent operands can be checked without enumerating their product.
    fn visit(
        self,
        state: &GameState,
        player: PlayerId,
        artifact: &Artifact,
        selected: Option<Activation>,
        emit: impl FnMut(Action),
    ) {
        if state.artifact_silenced_by_acid_rain(artifact) {
            return;
        }
        match self {
            Self::Relic(rule) => {
                relics::offer_artifact_abilities(state, player, artifact, rule, selected, emit)
            }
            Self::Equipment(rule) => {
                equipment::offer_artifact_abilities(state, player, artifact, rule, selected, emit)
            }
            Self::Collection { exceptional } => {
                collection::offer_artifact_abilities(state, player, artifact, exceptional, emit)
            }
            Self::DragShot => travel::offer_artifact(state, player, artifact, emit),
        }
    }

    pub(crate) fn activate<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        player: PlayerId,
        artifact: Artifact,
        action: Action,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> Result<(), &'static str> {
        let Action::ActivateAbility { ability, .. } = action else {
            return Err("illegal artifact ability choice");
        };
        let mut legal = false;
        self.visit(state, player, &artifact, Some(ability), |candidate| {
            legal |= candidate == action
        });
        if !legal {
            return Err("illegal artifact ability choice");
        }
        if TRACE {
            trace.push(TraceHit {
                card: artifact.card,
                controller: player,
                hook_kind: HookKind::Activate,
            });
        }
        let damage = match self {
            Self::Relic(rule) => {
                relics::activate_artifact_ability::<TRACE>(state, player, artifact, rule, action, trace)?
            }
            Self::Equipment(rule) => {
                let damage = equipment::activate_artifact_ability(state, player, artifact, rule, action)?;
                if state.projectile.is_some() {
                    crate::combat::projectile::resume::<TRACE, R>(state, registry, trace);
                }
                damage
            }
            Self::Collection { exceptional } => {
                collection::activate_artifact_ability(state, player, artifact, exceptional)?;
                None
            }
            Self::DragShot => {
                travel::activate_artifact::<TRACE, R>(state, player, artifact, registry, trace)?;
                None
            }
        };
        if let Some(damage) = damage {
            // The damage continuation owns settlement, including both
            // activators' credit if a player must order replacements.
            use crate::damage::scripted::{self, Return};
            scripted::start_effect::<TRACE, R>(
                state, damage.ctx, damage.hits, Return::Settlement, registry, trace,
            );
        } else if crate::resolution::draw::pending(state).is_none()
            && crate::damage::scripted::pending_return(state).is_none()
        {
            crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Ok(())
    }
}
