use crate::effects::{HookKind, TraceHit, consume_ward, lose_avatar_life};
use crate::engine::{Action, Activation, Penalty};
use crate::state::{GameState, PlayerId, Unit};

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Curses {
    pending_tax: [u8; 2],
    active_tax: [u8; 2],
    power: Vec<PowerCurse>,
}

impl Curses {
    pub(crate) const EMPTY: Self = Self {
        pending_tax: [0; 2],
        active_tax: [0; 2],
        power: Vec::new(),
    };
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct PowerCurse {
    penalty:i16,
    target: u16,
    expires_for: PlayerId,
}

impl Curses {
    pub(crate) fn begin_turn(&mut self, player: PlayerId) {
        self.power.retain(|curse| curse.expires_for != player);
        self.active_tax = [0; 2];
        self.active_tax[player as usize] = std::mem::take(&mut self.pending_tax[player as usize]);
    }

    pub(crate) fn tax(&self, player: PlayerId) -> u8 {
        self.active_tax[player as usize]
    }

    pub(crate) fn power_penalty(&self, unit: &Unit) -> i16 {
        if !unit.is_avatar {
            return 0;
        }
        self.power
            .iter()
            .filter(|curse| curse.target == unit.id)
            .fold(0i16, |total, curse| total.saturating_add(curse.penalty))
    }
}

fn can_curse(source: &Unit, player: PlayerId) -> bool {
    source.is_avatar
        && source.controller == player
        && !source.tapped
        && !source.silenced
        && !source.is_disabled()
        && matches!(source.card.relic_event(),Some(crate::generated_rule_permissions::RelicEvent::TapCurseAvatar{..}))
}

fn can_target(source: &Unit, target: &Unit) -> bool {
    target.is_avatar && target.region == source.region
}

pub(crate) fn offer(state: &GameState, player: PlayerId, source: &Unit, out: &mut Vec<Action>) {
    if !can_curse(source, player) {
        return;
    }
    for target in state
        .players
        .iter()
        .filter_map(|player| {
            state
                .unit_index(player.avatar_unit_id)
                .map(|index| &state.units[index])
        })
        .filter(|target| can_target(source, target))
    {
        for curse in [
            Penalty::SpellCost,
            Penalty::LifeLoss,
            Penalty::Power,
        ] {
            out.push(Action::activate(
                source.id,
                Activation::ApplyPenalty { target_id: target.id, penalty: curse },
            ));
        }
    }
}

pub(crate) fn activate<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
    target_id: u16,
    curse: Penalty,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let source_index = state.unit_index(source_id).ok_or("no Witch")?;
    let source = state.units[source_index];
    let target_index = state.unit_index(target_id).ok_or("no curse target")?;
    let target = state.units[target_index];
    if !can_curse(&source, player) || !can_target(&source, &target) {
        return Err("illegal Witch curse");
    }
    let Some(crate::generated_rule_permissions::RelicEvent::TapCurseAvatar{tax:cost,loss,penalty})=source.card.relic_event() else {return Err("missing curse")};
    state.units[source_index].tapped = true;
    if TRACE {
        trace.push(TraceHit {
            card: source.card,
            controller: player,
            hook_kind: HookKind::Activate,
        });
    }
    if target.controller != player && consume_ward(&mut state.units[target_index]) {
        return Ok(());
    }
    match curse {
        Penalty::SpellCost => {
            let tax = &mut state.witch_curses.pending_tax[target.controller as usize];
            *tax = tax.saturating_add(cost);
        }
        Penalty::LifeLoss => lose_avatar_life(state, target.controller, loss),
        Penalty::Power => {
            state.witch_curses.power.push(PowerCurse {
                penalty,
                target: target_id,
                expires_for: player,
            });
        }
    }
    Ok(())
}
