use crate::ecs::{geometry, prompt::PromptFrame};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, check_state_based_with};
use crate::grid::{Loc, nearby_mask};
use crate::state::{GameState, PlayerId, Unit};
use crate::summon::{Arrival, EntryBatch};
use smallvec::SmallVec;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Prompt {
    frame: PromptFrame<EffectCtx, Action>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    entry: Option<Box<(EntryBatch, Option<Arrival>)>>,
}

impl Prompt {
    pub(crate) fn source(&self) -> crate::cards::CardId {
        self.frame.continuation().source_card
    }

    pub(crate) fn chooser(&self) -> PlayerId {
        self.frame.chooser()
    }

    pub(crate) fn actions(&self, player: PlayerId, out: &mut Vec<Action>) {
        out.extend_from_slice(self.frame.choices(player));
    }

    pub(crate) fn defer_entry(&mut self, batch: EntryBatch, arrival: Option<Arrival>) {
        debug_assert!(self.entry.is_none());
        self.entry = Some(Box::new((batch, arrival)));
    }
}

fn eligible_targets(state: &GameState, ctx: &EffectCtx) -> SmallVec<[u16; 4]> {
    let mut units = SmallVec::new();
    let Some(crate::generated_rule_permissions::EntryChoice::StealthNearbyAlly{other_only,..})=ctx.source_card.entry_choice() else{return units};
    let mut include = |unit: &Unit| {
        if !unit.is_avatar && unit.controller == ctx.controller && (!other_only || Some(unit.id) != ctx.source_unit)
        {
            units.push(unit.id);
        }
    };
    if let Some(source_id) = ctx.source_unit {
        if let Some(source) = state.unit_index(source_id).map(|slot| &state.units[slot]) {
            for target in &state.units {
                if geometry::in_proximity(state, source, target, true) {
                    include(target);
                }
            }
        } else {
            let at = Loc {
                sq: ctx.sq,
                region: ctx.region,
            };
            let area = nearby_mask(ctx.sq, state.edges_connected());
            for target in &state.units {
                if geometry::overlaps_area(state, target, at, area) {
                    include(target);
                }
            }
        }
    } else {
        geometry::units_near_site(state, ctx.sq).for_each(include);
    }
    units.sort_unstable();
    units
}

pub(crate) fn start<const TRACE: bool>(
    state: &mut GameState,
    ctx: EffectCtx,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if let Some(choices) = crate::catalog::minion_genesis::genesis_choices(state, &ctx) {
        if TRACE {
            trace.push(TraceHit {
                card: ctx.source_card,
                controller: ctx.controller,
                hook_kind: HookKind::Genesis,
            });
        }
        if !choices.is_empty() {
            state.stealth_genesis = Some(Box::new(Prompt {
                frame: PromptFrame::open(state, ctx.controller, ctx, choices),
                entry: None,
            }));
        }
        return true;
    }
    let Some(crate::generated_rule_permissions::EntryChoice::StealthNearbyAlly{optional,..}) = ctx.source_card.entry_choice() else {
        return false;
    };
    if TRACE {
        trace.push(TraceHit {
            card: ctx.source_card,
            controller: ctx.controller,
            hook_kind: HookKind::Genesis,
        });
    }
    let mut choices: SmallVec<[Action; 4]> = eligible_targets(state, &ctx)
        .into_iter()
        .map(|unit_id| Action::ChooseEntity { entity_id: Some(unit_id) })
        .collect();
    if choices.is_empty() {
        return true;
    }
    if optional {
        choices.push(Action::ChooseEntity { entity_id: None });
    }
    state.stealth_genesis = Some(Box::new(Prompt {
        frame: PromptFrame::open(state, ctx.controller, ctx, choices),
        entry: None,
    }));
    true
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let prompt = state
        .stealth_genesis
        .as_ref()
        .expect("pending Genesis Stealth");
    let ctx = prompt.frame.continuation();
    let catalog = crate::catalog::minion_genesis::has_genesis(ctx.source_card);
    let unit_id = match action {
        Action::ChooseEntity { entity_id: unit_id } if !catalog => unit_id,
        Action::ChooseCard { card: Some(_) } if matches!(ctx.source_card.entry_choice(),Some(crate::generated_rule_permissions::EntryChoice::ProhibitSpellUntilNextTurn{..})) => None,
        Action::ChooseGenesisTarget { .. } if catalog => None,
        _ => return Err("expected a Genesis Stealth choice"),
    };
    if !prompt.frame.choices(player).contains(&action) {
        return Err("illegal Genesis Stealth choice");
    }
    if catalog && !matches!(ctx.source_card.entry_choice(),Some(crate::generated_rule_permissions::EntryChoice::ProhibitSpellUntilNextTurn{..}))
        && !crate::catalog::minion_genesis::genesis_choices(state, &ctx)
            .is_some_and(|choices| choices.contains(&action))
    {
        return Err("Genesis target is no longer eligible");
    }
    if unit_id.is_some_and(|id| !eligible_targets(state, &ctx).contains(&id)) {
        return Err("Genesis Stealth recipient is no longer eligible");
    }
    state
        .stealth_genesis
        .as_mut()
        .unwrap()
        .frame
        .accept(player, &action)
        .expect("validated Genesis Stealth choice");
    let Prompt { frame, entry } = *state.stealth_genesis.take().unwrap();
    frame.finish();
    if let Action::ChooseCard { card: Some(card) } = action {
        let ban = (ctx.controller, card);
        if !state.prohibited_spells.contains(&ban) {
            state.prohibited_spells.push(ban);
        }
    } else if catalog {
        crate::catalog::minion_genesis::resolve_genesis(state, &ctx, action);
        crate::catalog::forced_travel::run_queued::<TRACE, R>(state, registry, trace);
    } else if let Some(index) = unit_id.and_then(|id| state.unit_index(id))
        && !state.units[index].is_disabled()
        && !state.unit_cannot_be_modified(&state.units[index])
    {
        state.units[index].stealth = true;
    }
    if let Some(entry) = entry {
        let (batch, arrival) = *entry;
        batch.after_genesis::<TRACE, R>(arrival, state, registry, trace);
    } else {
        check_state_based_with::<TRACE, R>(state, registry, trace);
        crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
    }
    Ok(())
}

pub(crate) fn cancel(state: &mut GameState) {
    if let Some(prompt) = state.stealth_genesis.take()
        && let Some((batch, _)) = prompt.entry.as_deref()
    {
        batch.finish_canceled(state);
    }
}
