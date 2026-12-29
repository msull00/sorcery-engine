use crate::cards::{CardId, CardType};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::generated_cards::{MINION_TYPES, MORTAL_MINION_TYPE};
use crate::grid::{Loc, bit};
use crate::casting::minion::effect_locations;
use crate::state::{GameState, Unit};
use crate::summon::{EffectEntries, EntrySource};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Rescue {
    pub(crate) owner: crate::state::PlayerId,
    pub(crate) index: usize,
    card: CardId,
}

pub(crate) fn choices(state: &GameState, attacker: Unit) -> impl Iterator<Item = Rescue> + '_ {
    let terrain = state.terrain_masks();
    let player = attacker.controller;
    let have_space = state.remaining_unit_slots() > 0;
    let owner = state.effective_cemetery_owner(player);
    state.players[usize::from(owner)].cemetery
        .iter()
        .copied()
        .enumerate()
        .filter_map(move |(index, card)| {
            (have_space
                && card.def().cast_type() == CardType::Minion
                && (matches!(attacker.card.interaction(),Some(crate::generated_rule_permissions::Interaction::ReplaceAttackWithRescue{mortals_only:false})) || MINION_TYPES[usize::from(card.0)] & MORTAL_MINION_TYPE != 0)
                && effect_locations(state, player, card, &terrain)[attacker.region as usize]
                    & bit(attacker.sq)
                    != 0)
                .then_some(Rescue { owner, index, card })
        })
}

pub(crate) fn rescue<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    attacker: Unit,
    target_sq: u8,
    rescue: Rescue,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let player = attacker.controller;
    let dest = Loc {
        sq: attacker.sq,
        region: attacker.region,
    };
    let ctx = EffectCtx {
        source_card: attacker.card,
        source_unit: Some(attacker.id),
        controller: player,
        sq: dest.sq,
        region: dest.region,
        target_unit: None,
        target_sq: Some(target_sq),
    };
    if TRACE {
        trace.push(TraceHit {
            card: attacker.card,
            controller: player,
            hook_kind: HookKind::SiteAttackReplacement { sq: target_sq },
        });
    }
    #[cfg(feature = "ecs-replay")]
    crate::ecs::snapshot::clause_route(attacker.card, "Replacement", "Native", "britomart::rescue");
    let entry = crate::cemetery::entry(state, rescue.owner, rescue.index, player, dest);
    EffectEntries::new(EntrySource::Effect(ctx), [entry])
        .resume::<TRACE, R>(state, registry, trace);
}
