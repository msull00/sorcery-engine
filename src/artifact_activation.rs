//! One printed activation supplies both the action domain and its resolution.
use crate::effects::{HookKind, ScriptRegistry, TraceHit};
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

impl Ability {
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
        slot: usize,
        action: Action,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> Result<(), &'static str> {
        let artifact = &state.artifacts[slot];
        let Action::ActivateAbility { ability, .. } = action else {
            return Err("illegal artifact ability choice");
        };
        let mut legal = false;
        self.visit(state, player, artifact, Some(ability), |candidate| {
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
        match self {
            Self::Relic(rule) => {
                relics::activate_artifact_ability(state, player, slot, rule, action)
            }
            Self::Equipment(rule) => {
                equipment::activate_artifact_ability(state, player, slot, rule, action)?;
                crate::combat::projectile::resume::<TRACE, R>(state, registry, trace);
                Ok(())
            }
            Self::Collection { exceptional } => {
                collection::activate_artifact_ability(state, player, slot, exceptional)
            }
            Self::DragShot => {
                travel::activate_artifact::<TRACE, R>(state, player, slot, registry, trace)
            }
        }
    }
}
