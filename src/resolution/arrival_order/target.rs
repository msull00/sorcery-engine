//! Codex, Target. Order the triggers, declare their targets against the
//! unmodified realm and pay access costs. Recheck only targets at resolution.

use super::{Acting, Occurrence, Orders, Trigger};
use crate::catalog::{
    minion_entry, minion_flights, minion_genesis, minion_triggers, minion_turn_choices,
    site_triggers,
};
use crate::ecs::access::AccessPayload;
use crate::effects::{EffectCtx, ScriptRegistry, TraceHit};
use crate::engine::Action;
use crate::generated_rule_permissions::{
    EncounterGenesis, RevealGenesis, entry_choice::PromptedGenesis, resolution::Program,
};
use crate::grid::Loc;
use crate::hooks::minions::deathrite::{Decision, HookDeathrite};
use crate::state::{GameState, PlayerId, Site, Unit};
use smallvec::SmallVec;

type Offers = SmallVec<[Action; 4]>;

/// A missing target at declaration time cannot be supplied by an earlier
/// event. A site target follows the same occurrence through a site move.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum Binding {
    Unavailable,
    CollectionAccess(bool),
    Reply(Action),
    Site(Occurrence),
}

impl Binding {
    fn new(state: &GameState, action: Action) -> Self {
        match action {
            Action::ChooseSquare { sq: Some(sq) } => {
                Self::Site(state.sites[usize::from(sq)].expect("declared site").into())
            }
            _ => Self::Reply(action),
        }
    }

    fn recheck(self, state: &GameState, offers: &[Action]) -> Option<Action> {
        let reply = match self {
            Self::Unavailable | Self::CollectionAccess(_) => return None,
            Self::Reply(action) => action,
            Self::Site(site) => Action::ChooseSquare {
                sq: Some(site.find(state)?.sq),
            },
        };
        offers.contains(&reply).then_some(reply)
    }
}

fn actions(state: &GameState, prompt: impl AccessPayload) -> Offers {
    let mut out = Offers::new();
    prompt.actions(state, prompt.player(), |action| out.push(action));
    out
}

/// Only targeted choices belong here. Other selections (including the
/// units that fight at a targeted location) wait for the effect to resolve.
enum Genesis {
    Prompted,
    Entry(minion_entry::Step),
    Damage(minion_triggers::UnitRule),
    Select(&'static crate::generated_rule_permissions::resolution::Choice),
    Encounter(minion_flights::Prompt),
    Hide { diagonal: bool },
}

impl Genesis {
    fn for_unit(unit: &Unit) -> Option<Self> {
        use minion_flights::Prompt;
        let (definition, player, source) = (unit.card, unit.controller, unit.id);
        if let Some(rule) = definition.prompted_genesis() {
            return match rule {
                PromptedGenesis::Select { select, .. } if select.targeted() => Some(Self::Prompted),
                PromptedGenesis::MoveWeakerHere { .. } | PromptedGenesis::AdjacentArea { .. } => {
                    Some(Self::Prompted)
                }
                _ => None,
            };
        }
        if let Some(step) = minion_entry::targeted_genesis(definition) {
            return Some(Self::Entry(step));
        }
        if definition.has_combined_genesis_deathrite()
            && matches!(
                definition.hook_deathrite(),
                Some(HookDeathrite::KillAdjacentEnemyMinion)
            )
        {
            return Some(Self::Entry(minion_entry::Step::Deathrite(
                Decision::KillAdjacentEnemy,
            )));
        }
        if let Some(minion_triggers::MinionTriggerRule::GenesisMayDamageAdjacent { damage }) =
            definition.minion_trigger_rule()
        {
            return Some(Self::Damage(minion_triggers::UnitRule::MayDamageAdjacent {
                damage,
            }));
        }
        if let Some(rule) = definition.encounter_genesis() {
            return Some(Self::Encounter(match rule {
                EncounterGenesis::Banish { .. } => Prompt::Exorcist {
                    player,
                    source,
                    definition,
                },
                EncounterGenesis::FightTwoEnemyMinions { diagonal } => Prompt::ImpLocation {
                    player,
                    source,
                    diagonal,
                },
            }));
        }
        if let Some(RevealGenesis::HideCarriableUnderSite { diagonal }) =
            definition.reveal_genesis()
        {
            return Some(Self::Hide { diagonal });
        }
        match definition.genesis_program()? {
            Program::Select(rule) if rule.select.targeted() => Some(Self::Select(rule)),
            Program::Meet(rule) if rule.select.targeted() => {
                Some(Self::Encounter(Prompt::Contact {
                    player,
                    source,
                    rule,
                }))
            }
            _ => None,
        }
    }

    fn choices(&self, state: &GameState, unit: &Unit) -> Offers {
        let ctx = EffectCtx::from_unit(unit);
        let (source, player) = (unit.id, unit.controller);
        match *self {
            Self::Prompted => minion_genesis::genesis_choices(state, &ctx).unwrap_or_default(),
            Self::Entry(step) => minion_entry::choices(state, &ctx, step),
            Self::Damage(rule) => actions(
                state,
                minion_triggers::Prompt::Unit {
                    rule,
                    player,
                    source,
                },
            ),
            Self::Select(rule) => actions(
                state,
                minion_turn_choices::Prompt::Unit {
                    rule,
                    player,
                    source,
                },
            ),
            Self::Encounter(prompt) => actions(state, prompt),
            Self::Hide { diagonal } => {
                let at = Loc {
                    sq: unit.sq,
                    region: unit.region,
                };
                crate::revelation::hide_choices(state, at, source, player, diagonal).collect()
            }
        }
    }
}

pub(super) fn resolve_genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    unit: Unit,
    binding: Option<Binding>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(binding) = binding else {
        crate::engine::minion_genesis::<TRACE, R>(state, unit, registry, trace);
        return;
    };
    if let Binding::CollectionAccess(access) = binding {
        minion_turn_choices::resolve_collection::<TRACE>(state, unit, access, trace);
        return;
    }
    let Some(rule) = Genesis::for_unit(&unit) else {
        return;
    };
    // Capture already checked the source's abilities. Losing them later
    // cannot erase an event while its source remains in the realm.
    let Some(action) = binding.recheck(state, &rule.choices(state, &unit)) else {
        return;
    };
    let ctx = EffectCtx::from_unit(&unit);
    crate::summon::unit_genesis::begin::<TRACE>(state, &ctx, trace);
    match (rule, action) {
        (Genesis::Entry(step), _) => {
            minion_entry::resolve::<TRACE, R>(state, ctx, step, Some(action), registry, trace)
        }
        (Genesis::Prompted, _) => minion_genesis::resolve_genesis::<TRACE, R>(state, &ctx, action, registry, trace),
        (
            Genesis::Damage(rule),
            Action::ChooseEntity {
                entity_id: Some(id),
            },
        ) => minion_triggers::resolve_unit::<TRACE, R>(
            state,
            rule,
            unit.controller,
            unit.id,
            id,
            registry,
            trace,
        ),
        (Genesis::Damage(_), Action::ChooseEntity { entity_id: None }) => (),
        (
            Genesis::Select(rule),
            Action::ChooseEntity {
                entity_id: Some(id),
            },
        ) => minion_turn_choices::resolve_unit::<TRACE, R>(state, rule, unit.controller, unit.id, id, registry, trace),
        (Genesis::Encounter(prompt), _) => {
            minion_flights::resolve_encounter::<TRACE, R>(state, prompt, action, registry, trace)
        }
        (Genesis::Hide { .. }, Action::HideArtifact { artifact_id }) => {
            crate::revelation::hide_artifact(
                state,
                Loc {
                    sq: unit.sq,
                    region: unit.region,
                },
                artifact_id,
            )
        }
        _ => unreachable!("validated Genesis declaration"),
    }
    crate::catalog::forced_travel::run_queued::<TRACE, R>(state, registry, trace);
}

pub(super) fn resolve_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    site: Site,
    binding: Binding,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(prompt) = site_triggers::summon_target(site) else {
        return;
    };
    if let Some(action) = binding.recheck(state, &actions(state, prompt)) {
        site_triggers::resolve_reply::<TRACE, R>(state, prompt, action, registry, trace)
            .expect("validated site declaration");
    }
}

impl Trigger {
    fn target_slot(&mut self, state: &GameState) -> Option<(&mut Option<Binding>, Offers)> {
        let (slot, offers, force_single) = match self {
            Self::Genesis {
                unit_id,
                card,
                binding,
            }
            | Self::GrantedGenesis {
                unit_id,
                card,
                deathrite: false,
                binding,
            } if binding.is_none() => {
                let unit = Unit {
                    card: *card,
                    ..state.live_unit(*unit_id)?
                };
                if minion_turn_choices::banishes_from_collection(*card) {
                    let cost = crate::collection::access_cost(state);
                    if let Some(access) =
                        minion_turn_choices::forced_access(state, unit.controller, cost)
                    {
                        *binding = Some(Binding::CollectionAccess(access));
                        return None;
                    }
                    let offers = [true, false]
                        .into_iter()
                        .map(|pay| Action::ChoosePayment { pay })
                        .collect();
                    return Some((binding, offers));
                }
                let rule = Genesis::for_unit(&unit)?;
                let force = !matches!(rule, Genesis::Prompted | Genesis::Hide { .. });
                (binding, rule.choices(state, &unit), force)
            }
            Self::Site {
                source,
                granted: None,
                acting,
                binding,
                ..
            } if binding.is_none() && *acting != Acting::Watchers => {
                let prompt = site_triggers::summon_target(source.find(state)?)?;
                (binding, actions(state, prompt), false)
            }
            _ => return None,
        };
        match offers.as_slice() {
            [] => *slot = Some(Binding::Unavailable),
            [only] if force_single => *slot = Some(Binding::new(state, *only)),
            _ => return Some((slot, offers)),
        }
        None
    }
}

fn next<'a>(
    state: &GameState,
    orders: &'a mut Orders,
    player: PlayerId,
) -> Option<(&'a mut Option<Binding>, Offers)> {
    orders[usize::from(player)]
        .declared_mut()
        .iter_mut()
        .find_map(|trigger| trigger.target_slot(state))
}

pub(crate) fn next_targets(state: &GameState, orders: &mut Orders) -> Option<(PlayerId, Offers)> {
    crate::turn::order::storyline_order(state.active_player)
        .into_iter()
        .find_map(|player| next(state, orders, player).map(|(_, offers)| (player, offers)))
}

pub(crate) fn bind(state: &mut GameState, orders: &mut Orders, player: PlayerId, action: Action) {
    let (slot, _) = next(state, orders, player).expect("accepted target declaration");
    *slot = Some(match action {
        Action::ChoosePayment { pay } => {
            let access = pay && state.pay_mana(player, crate::collection::access_cost(state));
            Binding::CollectionAccess(access)
        }
        _ => Binding::new(state, action),
    });
}
