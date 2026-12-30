//! Untargeted resolution choice and duration for Enduring Faith.

use crate::catalog::book_of_blessings::Deferred;
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::effects::{EffectCtx, HookKind, TraceHit};
use crate::engine::Action;
use crate::state::{GameState, PlayerId, Unit};
use crate::unit_magic::FinalZone;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct EnduringFaith {
    player: PlayerId,
    zone: FinalZone,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Deferred::is_empty"))]
    blessings: Deferred,
}

fn eligible(unit: &Unit, player: PlayerId) -> bool {
    !unit.is_avatar && !unit.marked_for_death && unit.controller == player
}

impl AccessPayload for EnduringFaith {
    fn player(self) -> PlayerId {
        self.player
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        for unit in state.units.iter().filter(|unit| eligible(unit, player)) {
            offer(Action::ChooseUnit { unit_id: unit.id });
        }
    }
}

impl EnduringFaith {
    pub(crate) fn start<const TRACE: bool>(
        state: &mut GameState,
        ctx: EffectCtx,
        zone: FinalZone,
        blessings: Deferred,
        trace: &mut Vec<TraceHit>,
    ) {
        #[cfg(feature = "ecs-replay")]
        crate::ecs::snapshot::cast_route(ctx.source_card, "Native", "EnduringFaith::start");
        if TRACE {
            trace.push(TraceHit {
                card: ctx.source_card,
                controller: ctx.controller,
                hook_kind: HookKind::Cast,
            });
        }
        let player = ctx.controller;
        if state.units.iter().any(|unit| eligible(unit, player)) {
            state.spell_prompts.enduring_faith = Some(AccessPrompt::new(state, Self { player, zone, blessings }));
        } else {
            zone.transfer(state);
        }
    }

    pub(crate) fn respond<const TRACE: bool>(
        state: &mut GameState,
        player: PlayerId,
        action: Action,
        trace: &mut Vec<TraceHit>,
    ) -> Result<(), &'static str> {
        let refusal = "choose an allied minion for Enduring Faith";
        let Action::ChooseUnit { unit_id } = action else {
            return Err(refusal);
        };
        let index = state.unit_index(unit_id).ok_or(refusal)?;
        let unit = state.units[index];
        if !eligible(&unit, player) {
            return Err(refusal);
        }
        let spell = state
            .spell_prompts.enduring_faith
            .as_ref()
            .expect("pending Enduring Faith")
            .payload();
        AccessPrompt::complete(&mut state.spell_prompts.enduring_faith, player, action, refusal)?;
        spell.blessings.ward_chosen::<TRACE>(state, player, unit_id, trace);
        if !state.unit_protected_from_non_unit(&unit) {
            if matches!(spell.zone.card().spell_plan(),
                Some(crate::generated_rule_permissions::SpellPlan::RedirectNearbyAlliesUntilNextTurn { ward: true }))
            {
                state.grant_ward_at(index);
            }
        }
        // Redirecting damage changes the damage, not the unit (Codex, Modifying Damage), so neither
        // "can't be modified" nor protection from magic stops it.
        state.grant_redirect(unit_id, player);
        spell.zone.transfer(state);
        Ok(())
    }

    pub(crate) fn cancel(state: &mut GameState) {
        if let Some(prompt) = state.spell_prompts.enduring_faith.take() {
            prompt.payload().zone.transfer(state);
        }
    }
}
