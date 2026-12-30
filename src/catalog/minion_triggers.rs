//! Minions: Genesis, Deathrite and ability choices.

use crate::catalog::equipment_rules::unit_must_attack_mask_of_mayhem;
use super::minion_genesis::genesis_source;
use crate::engine::HandChoice;
use crate::cards::{CardId, CardType};
use crate::combat::AttackTarget;
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, check_state_based_with, CemeteryCard, UnitEffect};
use crate::grid::{Loc, Region};
use crate::movement::MovePath;
use crate::state::{GameState, Phase, PlayerId, Unit};
use crate::summon::{Arrival, EffectEntries, EffectEntry, EntryBatch, EntrySource};
use smallvec::SmallVec;

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    entry: Option<Box<(EntryBatch, Option<Arrival>)>>,
    /// Redmane Hyenas that became Demons.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    demons: Vec<u16>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        entry: None,
        demons: Vec::new(),
    };
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none() && self.entry.is_none() && self.demons.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MinionTriggerRule {
    RevealTransformAlliedMortal,
    EndTurnBanishTwoReturnOneFromThree,
    CompelEnemyAttack,
    MustAttackUnit,
    GenesisPrivateSpell,
    GenesisStepThenStrikeEnemies,
    GenesisStrikeOrWardNearbyAvatar,
    GenesisBanishFromOneCemetery { count: u8 },
    GenesisStrikeAvatarUnlessDiscard,
    GenesisMayReturnMinionDiedThisTurn,
    GenesisBanishBecomeDemon { count: u8, power_bonus: i8 },
    GenesisMayDamageAdjacent { damage: i16 },
}

/// Unit choices made while a Genesis resolves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum UnitRule {
    /// May deal 2 damage to a unit here or adjacent.
    MayDamageAdjacent { damage: i16 },
    /// Another allied minion draws a spell only it can cast.
    Gabriel,
    /// Strike target nearby enemy.
    GreenKnight,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Prompt {
    /// Choose one unit for `rule`; offered as `ChooseEntity`, and `None` declines a "may".
    Unit { rule: UnitRule, player: PlayerId, source: u16 },
    /// Discard a hand occurrence or decline and take a strike.
    Dreadwing { player: PlayerId, source: u16 },
    /// Choose a nearby avatar and the effect to apply to it.
    Raphael { player: PlayerId, source: u16 },
    /// Michael's step, offered as `ChooseUnitStep`.
    Michael { player: PlayerId, source: u16 },
    /// Summon a Horrible Hybrids on accepting (`ChooseEntity { Some }`).
    SummonFromCollection(EffectCtx),
    Access { ctx: EffectCtx, cost: u8 },
    /// Optionally return a physical minion that died this turn.
    Workers { player: PlayerId },
    /// Carrion Beetles: choose a cemetery, then cards from it, offered as cemetery choices.
    Beetles { player: PlayerId, owner: Option<PlayerId>, left: u8 },
    /// Redmane Hyena: banish up to `left` more cards from any cemeteries, or stop (`None`).
    Hyena { player: PlayerId, source: u16, left: u8, power_bonus: i8, demon: bool },
    /// Xeraphine Konrul: choose three dead minions, then the one that returns to hand.
    Xeraphine { player: PlayerId, picked: [usize; 3], count: u8 },
}

impl AccessPayload for Prompt {
    fn source(self, state: &GameState) -> Option<CardId> {
        match self {
            Self::Unit { source, .. }
            | Self::Dreadwing { source, .. }
            | Self::Raphael { source, .. }
            | Self::Michael { source, .. }
            | Self::Hyena { source, .. } => state.unit_index(source).map(|i| state.units[i].card),
            Self::Access { ctx, .. } | Self::SummonFromCollection(ctx) => Some(ctx.source_card),
            Self::Workers { .. } | Self::Beetles { .. } | Self::Xeraphine { .. } => None,
        }
    }

    fn player(self) -> PlayerId {
        match self {
            Self::Unit { player, .. }
            | Self::Dreadwing { player, .. }
            | Self::Raphael { player, .. }
            | Self::Michael { player, .. }
            | Self::Workers { player }
            | Self::Beetles { player, .. }
            | Self::Hyena { player, .. }
            | Self::Xeraphine { player, .. } => player,
            Self::Access { ctx, .. } | Self::SummonFromCollection(ctx) => ctx.controller,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if self.player() != player {
            return;
        }
        match self {
            Self::Unit { rule, source, .. } => {
                for id in unit_candidates(state, rule, source) {
                    offer(Action::ChooseEntity { entity_id: Some(id) });
                }
                if matches!(rule, UnitRule::MayDamageAdjacent { .. }) {
                    offer(Action::ChooseEntity { entity_id: None });
                }
            }
            Self::Dreadwing { player, .. } => {
                let hand = &state.players[usize::from(player)].hand;
                for (index, card) in hand.iter().enumerate() {
                    if !hand[..index].contains(card) {
                        offer(Action::discard(index));
                    }
                }
                offer(Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
            }
            Self::Raphael { source, .. } => {
                for unit_id in raphael_targets(state, source) {
                    for effect in [UnitEffect::Strike, UnitEffect::GrantWard] {
                        offer(Action::ChooseUnitEffect { unit_id, effect });
                    }
                }
            }
            Self::Michael { source, .. } => {
                for dest in michael_steps(state, source) {
                    offer(Action::ChooseUnitStep { unit_id: source, dest });
                }
            }
            Self::SummonFromCollection(ctx) => {
                offer(Action::ChooseEntity { entity_id: ctx.source_unit });
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::Access { cost, .. } => {
                if state.available_mana(player) >= u16::from(cost) {
                    offer(Action::ChoosePayment { pay: true });
                }
                offer(Action::ChoosePayment { pay: false });
            }
            Self::Workers { player } => {
                for slot in returnable(state, player) {
                    offer(Action::ChooseCemeteryCard { card: Some(slot) });
                }
                offer(Action::ChooseCemeteryCard { card: None });
            }
            Self::Beetles { owner: None, player, .. } => {
                for owner in open_piles(state, player) {
                    offer(Action::ChoosePlayer { player: owner });
                }
            }
            Self::Beetles { owner: Some(owner), .. } => {
                for index in 0..state.players[usize::from(owner)].cemetery.len() {
                    offer(Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) });
                }
            }
            Self::Xeraphine { player, picked, count } => {
                let choosing = count < 3;
                let owner = state.effective_cemetery_owner(player);
                let own = &state.players[usize::from(owner)].cemetery;
                for (index, card) in own.iter().enumerate() {
                    let taken = picked[..usize::from(count)].contains(&index);
                    if choosing != taken && (card.def().cast_type() == CardType::Minion || !choosing) {
                        offer(Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) });
                    }
                }
                if choosing {
                    offer(Action::ChooseCemeteryCard { card: None });
                }
            }
            Self::Hyena { player, .. } => {
                for owner in beetle_piles(state, player) {
                    for index in 0..state.players[usize::from(owner)].cemetery.len() {
                        offer(Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) });
                    }
                }
                offer(Action::ChooseCemeteryCard { card: None });
            }
        }
    }
}

fn open(state: &mut GameState, prompt: Prompt) {
    state.minion_triggers.prompt = Some(AccessPrompt::new(state, prompt));
}

// --- Targets ---

fn unit_candidates(state: &GameState, rule: UnitRule, source: u16) -> SmallVec<[u16; 8]> {
    // A dying unit is still in the realm while its Deathrite resolves, and The Geistwood
    // makes a Genesis a Deathrite.
    let Some(source) = state.unit_index(source).map(|index| state.units[index]) else {
        return SmallVec::new();
    };
    state
        .units
        .iter()
        .filter(|unit| unit.id != source.id && unit.is_alive())
        .filter(|unit| match rule {
            UnitRule::MayDamageAdjacent { .. } => {
                geometry::in_proximity(state, &source, unit, false) && state.can_target_unit(&source, unit)
            }
            UnitRule::Gabriel => unit.controller == source.controller && !unit.is_avatar,
            UnitRule::GreenKnight => {
                unit.controller != source.controller
                    && geometry::in_proximity(state, &source, unit, true)
                    && state.can_see_unit(&source, unit)
            }
        })
        .map(|unit| unit.id)
        .collect()
}

/// Avatars nearby Raphael that its Genesis can target.
fn raphael_targets(state: &GameState, source: u16) -> SmallVec<[u16; 2]> {
    let Some(source) = state.unit_index(source).map(|index| state.units[index]) else {
        return SmallVec::new();
    };
    state
        .units
        .iter()
        .filter(|unit| {
            unit.is_avatar
                && unit.is_alive()
                && geometry::in_proximity(state, &source, unit, true)
                && state.can_see_unit(&source, unit)
        })
        .map(|unit| unit.id)
        .collect()
}

fn michael_steps(state: &GameState, source: u16) -> SmallVec<[Loc; 8]> {
    let Some(unit) = state.live_unit(source) else {
        return SmallVec::new();
    };
    let here = Loc { sq: unit.sq, region: unit.region };
    let reach = state.reachable_by(&unit, state.terrain_masks(), 1);
    let mut steps = SmallVec::new();
    for region in [Region::Surface, Region::Underground, Region::Underwater, Region::Void] {
        for sq in geometry::squares(reach[region as usize]) {
            let dest = Loc { sq, region };
            if dest != here {
                steps.push(dest);
            }
        }
    }
    steps
}

/// Death deposits are tracked by their current physical slot, even after
/// equal copies are banished, recycled, or added by another effect.
fn returnable(state: &GameState, player: PlayerId) -> impl Iterator<Item = CemeteryCard> + '_ {
    let owner = state.effective_cemetery_owner(player);
    state.players[usize::from(owner)].died_this_turn.iter().map(move |&index| CemeteryCard { owner, index })
}

/// Cemeteries `player` may banish from, empty ones included.
fn open_piles(state: &GameState, player: PlayerId) -> SmallVec<[PlayerId; 2]> {
    (0..2u8)
        .filter(|&owner| !crate::catalog::site_triggers::cemetery_protected_from_opponent(state, owner, player))
        .collect()
}

/// Cemeteries `player` may banish a card from.
fn beetle_piles(state: &GameState, player: PlayerId) -> SmallVec<[PlayerId; 2]> {
    let mut piles = open_piles(state, player);
    piles.retain(|owner| !state.players[usize::from(*owner)].cemetery.is_empty());
    piles
}

// --- Genesis ---

fn strike<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, source: u16, target: u16, registry: &R, trace: &mut Vec<TraceHit>,
) {
    if state.unit_index(source).is_some() && state.live_unit(target).is_some() {
        crate::damage::scripted::start_strike::<TRACE, R>(
            state, source, target, crate::damage::scripted::Return::Caller, registry, trace,
        );
    }
}

/// Strike every enemy sharing Michael's location.
fn strike_enemies_here<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, source: u16, registry: &R, trace: &mut Vec<TraceHit>,
) {
    let Some(michael) = state.live_unit(source) else { return };
    let victims: SmallVec<[u16; 8]> = state
        .units
        .iter()
        .filter(|unit| {
            unit.controller != michael.controller
                && unit.is_alive()
                && geometry::units_share_location(state, &michael, unit)
        })
        .map(|unit| unit.id)
        .collect();
    let strikes = crate::engine::strike_units_together(state, source, &victims);
    crate::damage::scripted::start_group::<TRACE, R>(state, strikes, None, registry, trace);
}

pub(crate) fn resolve_unit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    rule: UnitRule,
    player: PlayerId,
    source: u16,
    target: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if !unit_candidates(state, rule, source).contains(&target) {
        return;
    }
    match rule {
        UnitRule::MayDamageAdjacent { damage } => {
            if let Some(unit) = state.unit_index(source).map(|index| state.units[index])
                && let Some(index) = state.unit_index(target)
                && !crate::effects::unit_ward_blocks(&mut state.units[index], player)
            {
                crate::damage::scripted::start_effect::<TRACE, R>(
                    state, EffectCtx::from_unit(&unit), [(target, damage)],
                    crate::damage::scripted::Return::Caller, registry, trace,
                );
            }
        }
        UnitRule::Gabriel => crate::resolution::draw::private::<TRACE>(state, player, target, 1, trace),
        UnitRule::GreenKnight => {
            let strikes = crate::engine::strike_units_together(state, source, &[target]);
            crate::damage::scripted::start_group::<TRACE, R>(state, strikes, None, registry, trace);
        }
    }
}

/// Resolve or open the unit choice for a Genesis or Deathrite. One candidate needs no choice
/// unless the effect is a "may".
fn choose_unit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    rule: UnitRule,
    player: PlayerId,
    source: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let candidates = unit_candidates(state, rule, source);
    match candidates.as_slice() {
        [] => {}
        [only] if !matches!(rule, UnitRule::MayDamageAdjacent { .. }) => resolve_unit::<TRACE, R>(state, rule, player, source, *only, registry, trace),
        _ => open(state, Prompt::Unit { rule, player, source }),
    }
}

fn start_dreadwing<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, source: u16, registry: &R, trace: &mut Vec<TraceHit>,
) {
    if state.players[usize::from(player)].hand.is_empty() {
        strike_avatar::<TRACE, R>(state, player, source, registry, trace);
    } else {
        open(state, Prompt::Dreadwing { player, source });
    }
}

fn strike_avatar<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, source: u16, registry: &R, trace: &mut Vec<TraceHit>,
) {
    if let Some(avatar) = state.avatar_of(player).map(|avatar| avatar.id) {
        strike::<TRACE, R>(state, source, avatar, registry, trace);
    }
}

fn start_michael<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    source: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    match michael_steps(state, source).as_slice() {
        [] => strike_enemies_here::<TRACE, R>(state, source, registry, trace),
        [only] => step_michael::<TRACE, R>(state, source, *only, registry, trace),
        _ => open(state, Prompt::Michael { player, source }),
    }
}

fn step_michael<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    source: u16,
    dest: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if let Some(path) = MovePath::from_steps(&[dest]) {
        crate::movement::walk::<TRACE, R>(state, source, path, registry, trace);
    }
    strike_enemies_here::<TRACE, R>(state, source, registry, trace);
}

fn start_raphael(state: &mut GameState, player: PlayerId, source: u16) {
    if !raphael_targets(state, source).is_empty() {
        open(state, Prompt::Raphael { player, source });
    }
}

/// Access is priced before a trigger can take any cards, including automatic
/// payments. Accepted access continues without replaying Genesis or its trace.
fn begin_cemetery(state: &mut GameState, ctx: EffectCtx) {
    let player = ctx.controller;
    match state.cemetery_access(player) {
        crate::cemetery::Access::Free => resolve_cemetery(state, ctx),
        crate::cemetery::Access::Offer(cost) => open(state, Prompt::Access { ctx, cost }),
        crate::cemetery::Access::Unavailable => {}
    }
}

fn resolve_cemetery(state: &mut GameState, ctx: EffectCtx) {
    use MinionTriggerRule::*;
    let player = ctx.controller;
    match ctx.source_card.minion_trigger_rule() {
        Some(GenesisMayReturnMinionDiedThisTurn) => open(state, Prompt::Workers { player }),
        Some(GenesisBanishFromOneCemetery { count }) => start_beetles(state, player, count),
        Some(GenesisBanishBecomeDemon { count, power_bonus }) => {
            if let Some(source) = ctx.source_unit {
                start_hyena(state, player, source, count, power_bonus);
            }
        }
        Some(EndTurnBanishTwoReturnOneFromThree) => {
            open(state, Prompt::Xeraphine { player, picked: [0; 3], count: 0 });
        }
        _ => unreachable!("cemetery access requires a cemetery effect"),
    }
}

fn start_beetles(state: &mut GameState, player: PlayerId, count: u8) {
    if count == 0 { return; }
    if beetle_piles(state, player).is_empty() { return; }
    match open_piles(state, player).as_slice() {
        [] => {}
        [only] => advance_beetles(state, player, *only, count),
        _ => open(state, Prompt::Beetles { player, owner: None, left: count }),
    }
}

/// Banish from `owner`'s cemetery; the cards are chosen one at a time, and the rest follow
/// automatically once the cemetery is no larger than what is left to banish.
fn advance_beetles(state: &mut GameState, player: PlayerId, owner: PlayerId, left: u8) {
    let seat = &mut state.players[usize::from(owner)];
    if left > 0 && seat.cemetery.len() <= usize::from(left) {
        while let Some(card) = seat.cemetery.pop() {
            seat.banished.push(card);
        }
        seat.plundered_cemetery.clear();
        seat.died_this_turn.clear();
    } else if left > 0 {
        open(state, Prompt::Beetles { player, owner: Some(owner), left });
    }
}

/// Dead minions in `player`'s own cemetery.
fn dead_own(state: &GameState, player: PlayerId) -> usize {
    state.controlled_cemetery(player).iter().filter(|card| card.def().cast_type() == CardType::Minion).count()
}

fn finish_xeraphine(state: &mut GameState, player: PlayerId, picked: [usize; 3], returning: usize) {
    let mut order = picked;
    order.sort_unstable_by(|a, b| b.cmp(a));
    let owner = state.effective_cemetery_owner(player);
    let seat = &mut state.players[usize::from(owner)];
    for index in order {
        let card = seat.remove_cemetery_card(index);
        if index == returning {
            seat.hand.push(card);
        } else {
            seat.banished.push(card);
        }
    }
}

fn start_hyena(state: &mut GameState, player: PlayerId, source: u16, count: u8, power_bonus: i8) {
    if count == 0 { return; }
    if !beetle_piles(state, player).is_empty() {
        open(state, Prompt::Hyena { player, source, left: count, power_bonus, demon: false });
    }
}

/// Banishing is done: any Demon among the cards turns the Hyena into one with +2 power for good.
fn finish_hyena(state: &mut GameState, source: u16, demon: bool, power_bonus: i8) {
    let Some(index) = state.unit_index(source).filter(|&index| state.units[index].is_alive()) else { return };
    if demon {
        state.units[index].power_mod = state.units[index].power_mod.saturating_add(power_bonus);
        state.minion_triggers.demons.push(source);
    }
}

/// Whether `unit` is a Redmane Hyena that became a Demon.
pub(crate) fn hyena_demon(state: &GameState, unit: &Unit) -> bool {
    !unit.is_avatar && state.minion_triggers.demons.contains(&unit.id)
}

pub(crate) fn genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: &EffectCtx, registry: &R, trace: &mut Vec<TraceHit>,
) -> bool {
    use MinionTriggerRule::*;
    let Some(rule) = ctx.source_card.minion_trigger_rule() else { return false };
    let Some(source) = genesis_source::<TRACE>(state, ctx, trace) else { return true };
    let player = ctx.controller;
    match rule {
        GenesisMayDamageAdjacent { damage } => choose_unit::<TRACE, R>(state, UnitRule::MayDamageAdjacent { damage }, player, source, registry, trace),
        GenesisPrivateSpell => choose_unit::<TRACE, R>(state, UnitRule::Gabriel, player, source, registry, trace),
        GenesisStrikeAvatarUnlessDiscard => start_dreadwing::<TRACE, R>(state, player, source, registry, trace),
        GenesisStepThenStrikeEnemies => start_michael::<TRACE, R>(state, player, source, registry, trace),
        GenesisStrikeOrWardNearbyAvatar => start_raphael(state, player, source),
        GenesisMayReturnMinionDiedThisTurn => {
            if returnable(state, player).next().is_some() {
                begin_cemetery(state, *ctx);
            }
        }
        GenesisBanishFromOneCemetery { count } | GenesisBanishBecomeDemon { count, .. } => {
            if count != 0 && crate::cemetery::accessible_cards(state, player).next().is_some() {
                begin_cemetery(state, *ctx);
            }
        }
        _ => return false,
    }
    true
}

// --- End of turn ---

pub(crate) fn has_end_trigger(card: CardId) -> bool {
    card.minion_trigger_rule() == Some(MinionTriggerRule::EndTurnBanishTwoReturnOneFromThree)
}

/// Native end-of-turn triggers. Returns whether the card is handled here.
pub(crate) fn end_of_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if !has_end_trigger(ctx.source_card) {
        return false;
    }
    if ctx.source_unit.and_then(|id| state.live_unit(id)).is_none() {
        return true;
    }
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::EndOfTurn);
    if dead_own(state, ctx.controller) >= 3 {
        begin_cemetery(state, *ctx);
    }
    true
}

// --- Deathrite ---

pub(crate) fn has_deathrite(card: CardId) -> bool {
    card.minion_deathrite().is_some()
}

fn collection_target(state: &GameState, ctx: &EffectCtx) -> Option<CardId> {
    let crate::sites::rules::MinionDeathrite::MaySummonFromCollection(minion) = ctx.source_card.minion_deathrite()? else {
        return None;
    };
    let at = Loc { sq: ctx.sq, region: ctx.region };
    (state.players[usize::from(ctx.controller)].collection.contains(&minion)
        && crate::casting::minion::can_attempt_fixed_summon(state, minion, at))
        .then_some(minion)
}

/// Deathrites owned by this batch. Returns true when the card is handled here.
pub(crate) fn deathrite<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if !has_deathrite(ctx.source_card) {
        return false;
    }
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::Deathrite);
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, ctx.source_unit, None);
    let Some(source) = ctx.source_unit else { return true };
    match ctx.source_card.minion_deathrite() {
        Some(crate::sites::rules::MinionDeathrite::DeathriteStrikeNearbyEnemy) => {
            choose_unit::<TRACE, R>(state, UnitRule::GreenKnight, ctx.controller, source, registry, trace)
        }
        Some(crate::sites::rules::MinionDeathrite::MaySummonFromCollection(_)) => {
            if collection_target(state, &ctx).is_some() {
                open(state, Prompt::SummonFromCollection(ctx));
            }
        }
        Some(crate::sites::rules::MinionDeathrite::RevealAndSummon { count, target }) => {
            reveal_and_summon::<TRACE, R>(state, ctx, target, count, registry, trace)
        }
        None => unreachable!("checked deathrite rule"),
    }
    true
}

/// Reveals the next `count` spells, summons every copy of `wanted` among them to the dying
/// unit's site, and puts the rest on the bottom of the spellbook in a random order.
fn reveal_and_summon<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    wanted: CardId,
    count: u8,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let player = ctx.controller;
    let at = Loc { sq: ctx.sq, region: Region::Surface };
    let mut revealed: SmallVec<[CardId; 8]> = SmallVec::new();
    for _ in 0..count {
        match state.players[usize::from(player)].take_spellbook_top() {
            Some(card) => revealed.push(card),
            None => break,
        }
    }
    let mut slots = state.remaining_unit_slots();
    let mut entries: SmallVec<[EffectEntry; 5]> = SmallVec::new();
    let mut bottom: SmallVec<[CardId; 5]> = SmallVec::new();
    for card in revealed {
        if card == wanted && slots > 0 && crate::casting::minion::can_attempt_fixed_summon(state, card, at) {
            slots -= 1;
            entries.push(EffectEntry::new(state, crate::summon::Origin::Spellbook, card, player, player, at));
        } else {
            bottom.push(card);
        }
    }
    state.shuffle(&mut bottom);
    let seat = &mut state.players[usize::from(player)];
    seat.forget_spellbook_order();
    for card in bottom {
        seat.spellbook.insert(0, card);
    }
    EffectEntries::new(EntrySource::Effect(ctx), entries).resume::<TRACE, R>(state, registry, trace);
}

fn summon_from_collection<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let player = ctx.controller;
    let at = Loc { sq: ctx.sq, region: ctx.region };
    let Some(minion) = collection_target(state, &ctx) else { return };
    if !crate::collection::take_copy(state, player, minion) { return; }
    let entry = EffectEntry::new(state, crate::summon::Origin::Collection, minion, player, player, at);
    EffectEntries::new(EntrySource::Effect(ctx), [entry]).resume::<TRACE, R>(state, registry, trace);
}

// --- Prompt response ---

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let payload = AccessPrompt::take_reply(
        &mut state.minion_triggers.prompt, player, action,
        "no minion choice pending", "invalid minion choice",
    )?;
    match (payload, action) {
        (Prompt::Unit { rule, player, source }, Action::ChooseEntity { entity_id: Some(target) }) => {
            resolve_unit::<TRACE, R>(state, rule, player, source, target, registry, trace);
        }
        (Prompt::Unit { .. }, Action::ChooseEntity { entity_id: None }) => {}
        (Prompt::Dreadwing { player, .. }, Action::ChooseHandCard { choice: HandChoice::Discard { hand_idx } }) => {
            crate::effects::discard_at(state, player, hand_idx);
        }
        (Prompt::Dreadwing { player, source }, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard }) => {
            strike_avatar::<TRACE, R>(state, player, source, registry, trace);
        }
        (Prompt::Raphael { source, .. }, Action::ChooseUnitEffect { unit_id, effect }) => {
            if raphael_targets(state, source).contains(&unit_id) {
                match effect {
                    UnitEffect::Strike => strike::<TRACE, R>(state, source, unit_id, registry, trace),
                    UnitEffect::GrantWard => { crate::effects::grant_ward(state, unit_id); }
                }
            }
        }
        (Prompt::Michael { source, .. }, Action::ChooseUnitStep { dest, .. }) => {
            step_michael::<TRACE, R>(state, source, dest, registry, trace);
        }
        (Prompt::SummonFromCollection(ctx), Action::ChooseEntity { entity_id: Some(_) }) => {
            summon_from_collection::<TRACE, R>(state, ctx, registry, trace);
        }
        (Prompt::SummonFromCollection(_), Action::ChooseEntity { entity_id: None }) => {}
        (Prompt::Access { ctx, cost }, Action::ChoosePayment { pay }) => {
            if pay {
                state.record_mana_spent(player, u16::from(cost));
                resolve_cemetery(state, ctx);
            }
        }
        (Prompt::Workers { .. }, Action::ChooseCemeteryCard { card: Some(CemeteryCard { index, owner }) }) => {
            let seat = &mut state.players[usize::from(owner)];
            let card = seat.remove_cemetery_card(index);
            seat.hand.push(card);
        }
        (Prompt::Workers { .. }, Action::ChooseCemeteryCard { card: None }) => {}
        (Prompt::Beetles { player, owner: None, left }, Action::ChoosePlayer { player: owner }) => {
            advance_beetles(state, player, owner, left);
        }
        (
            Prompt::Beetles { player, owner: Some(owner), left },
            Action::ChooseCemeteryCard { card: Some(CemeteryCard { index, .. }) },
        ) => {
            let seat = &mut state.players[usize::from(owner)];
            let card = seat.remove_cemetery_card(index);
            seat.banished.push(card);
            advance_beetles(state, player, owner, left - 1);
        }
        (
            Prompt::Hyena { player, source, left, power_bonus, demon },
            Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) },
        ) => {
            let seat = &mut state.players[usize::from(owner)];
            let card = seat.remove_cemetery_card(index);
            seat.banished.push(card);
            let demon = demon || state.types_off_realm(owner, card)
                & crate::generated_cards::DEMON_MINION_TYPE != 0;
            if left > 1 && !beetle_piles(state, player).is_empty() {
                open(state, Prompt::Hyena { player, source, left: left - 1, power_bonus, demon });
            } else {
                finish_hyena(state, source, demon, power_bonus);
            }
        }
        (
            Prompt::Xeraphine { player, mut picked, count },
            Action::ChooseCemeteryCard { card: Some(CemeteryCard { index, .. }) },
        ) => {
            if count < 3 {
                picked[usize::from(count)] = index;
                open(state, Prompt::Xeraphine { player, picked, count: count + 1 });
            } else {
                finish_xeraphine(state, player, picked, index);
            }
        }
        (Prompt::Xeraphine { .. }, Action::ChooseCemeteryCard { card: None }) => {}
        (Prompt::Hyena { source, power_bonus, demon, .. }, Action::ChooseCemeteryCard { card: None }) => {
            finish_hyena(state, source, demon, power_bonus);
        }
        _ => unreachable!("validated minion choice"),
    }
    if state.minion_triggers.prompt.is_none() {
        if let Some(entry) = state.minion_triggers.entry.take() {
            let (batch, arrival) = *entry;
            batch.after_genesis::<TRACE, R>(arrival, state, registry, trace);
        } else if state.death_flow.is_none() && state.phase != Phase::Over {
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
    }
    Ok(())
}

pub(crate) fn defer_entry(state: &mut GameState, batch: EntryBatch, arrival: Option<Arrival>) {
    EntryBatch::append_parent(&mut state.minion_triggers.entry, Box::new((batch, arrival)));
}

pub(crate) fn cancel(state: &mut GameState) {
    state.minion_triggers.prompt = None;
    if let Some(entry) = state.minion_triggers.entry.take() {
        entry.0.finish_canceled(state);
    }
}

// --- Forced attacks ---

fn compels_attack(state: &GameState, other: &Unit, player: PlayerId) -> bool {
    other.controller != player && other.is_alive()
        && crate::abilities_layer::has_active_rule(state, other, |card| {
            card.minion_trigger_rule() == Some(MinionTriggerRule::CompelEnemyAttack)
        })
}

/// The attacks `unit` is obliged to make from `anchor`: any unit for Tvinnax Berserker, any target
/// for a minion bound by Mask of Mayhem (`masked`), and an enemy Green Knight in preference to
/// anything else for the enemy's minions.
fn obliged_targets(state: &GameState, unit: &Unit, anchor: Loc, masked: bool) -> SmallVec<[AttackTarget; 4]> {
    let mut out = SmallVec::new();
    let berserk = crate::abilities_layer::has_active_rule(state, unit, |card| {
        card.minion_trigger_rule() == Some(MinionTriggerRule::MustAttackUnit)
    });
    let knights = !unit.is_avatar
        && state.units.iter().any(|other| compels_attack(state, other, unit.controller));
    if !berserk && !knights && !masked {
        return out;
    }
    let targets: SmallVec<[AttackTarget; 8]> = crate::combat::attack_targets(state, unit, anchor).collect();
    let is_knight = |target: &AttackTarget| match *target {
        AttackTarget::Unit(id) | AttackTarget::UnitAt { unit_id: id, .. } => state.unit_index(id).is_some_and(|slot| {
            let other = &state.units[slot];
            compels_attack(state, other, unit.controller)
        }),
        _ => false,
    };
    if knights && targets.iter().any(is_knight) {
        out.extend(targets.iter().copied().filter(is_knight));
    } else if masked {
        out.extend(targets);
    } else if berserk {
        out.extend(targets.into_iter().filter(|target| {
            matches!(target, AttackTarget::Unit(_) | AttackTarget::UnitAt { .. })
        }));
    }
    out
}

fn move_attack(action: &Action) -> Option<(u16, Option<Loc>, Option<AttackTarget>)> {
    match action {
        Action::AttackUnit { attacker_id, target_id } => Some((*attacker_id, None, Some(AttackTarget::Unit(*target_id)))),
        Action::AttackUnitAt { attacker_id, target_id, at } => {
            Some((*attacker_id, None, Some(AttackTarget::UnitAt { unit_id: *target_id, at: *at })))
        }
        Action::AttackSite { attacker_id, sq } => Some((*attacker_id, None, Some(AttackTarget::SiteAt(*sq)))),
        Action::MoveUnit { unit_id, dest } => Some((*unit_id, Some(*dest), None)),
        Action::MoveAndAttack { attacker_id, dest, target } => Some((*attacker_id, Some(*dest), Some(*target))),
        Action::MoveByPath { unit_id, path, attack } => Some((*unit_id, path.steps().last(), *attack)),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Compliance {
    Meets,
    /// A move out of Mask of Mayhem's reach. The minion doesn't have to attack afterwards (FAQ,
    /// Mask of Mayhem).
    Escapes,
    Breaks,
}

/// Whether `action` meets the unit's obligation: it attacks an obliged target, or moves to a
/// location where one can be attacked.
fn complies(state: &GameState, action: &Action) -> Option<(u16, Compliance)> {
    let (attacker, dest, target) = move_attack(action)?;
    let unit = &state.units[state.unit_index(attacker)?];
    let here = Loc { sq: unit.sq, region: unit.region };
    let anchor = dest.unwrap_or(here);
    let masked = unit_must_attack_mask_of_mayhem(state, unit);
    let obliged = obliged_targets(state, unit, anchor, masked);
    let target = target.map(|target| match (target, dest) {
        (AttackTarget::SiteAt(sq), None) if sq == here.sq => AttackTarget::Site,
        (AttackTarget::SiteAt(sq), Some(dest)) if sq == dest.sq => AttackTarget::Site,
        (target, _) => target,
    });
    let compliant = match target {
        Some(target) => obliged.contains(&target),
        // A forced attack here is already offered directly. Only a real move
        // can defer the choice until the unit arrives.
        None => dest.is_some() && !obliged.is_empty(),
    };
    let escapes = || {
        masked && target.is_none()
            && !unit_must_attack_mask_of_mayhem(state, &crate::ecs::geometry::at_anchor(unit, anchor))
    };
    Some((attacker, if compliant {
        Compliance::Meets
    } else if escapes() {
        Compliance::Escapes
    } else {
        Compliance::Breaks
    }))
}

pub(crate) fn has_attack_obligations(state: &GameState) -> bool {
    state.units.iter().any(|unit| {
        crate::abilities_layer::has_active_rule(state, unit, |card| {
            matches!(
                card.minion_trigger_rule(),
                Some(MinionTriggerRule::MustAttackUnit | MinionTriggerRule::CompelEnemyAttack)
            )
        })
    }) || crate::catalog::equipment_rules::attacks_are_mandatory_somewhere(state)
}

/// Tvinnax Berserker, a minion near Mask of Mayhem and an enemy that can attack The Green Knight
/// must attack, and an avatar in the void must play a site under itself. Codex, Mandatory Actions:
/// they're resolved during the main phase before doing anything else, 1 at a time in any order. So
/// while such an action is possible, nothing else is offered. Returns whether one is.
pub(crate) fn enforce_mandatory(state: &GameState, player: PlayerId, out: &mut Vec<Action>) -> bool {
    let foundation = crate::sites::play::void_under_avatar(state, player);
    let founds = |action: &Action| foundation.is_some_and(|sq| crate::sites::play::plays_site_at(action, sq));
    let obliged: SmallVec<[u16; 4]> = if has_attack_obligations(state) {
        out.iter()
            .filter_map(|action| complies(state, action))
            .filter(|&(_, compliance)| compliance == Compliance::Meets)
            .map(|(attacker, _)| attacker)
            .collect()
    } else {
        SmallVec::new()
    };
    if obliged.is_empty() && !out.iter().any(founds) {
        return false;
    }
    out.retain(|action| {
        founds(action)
            || complies(state, action)
                .is_some_and(|(attacker, compliance)| compliance != Compliance::Breaks && obliged.contains(&attacker))
    });
    true
}

/// Direct actions share the mandatory window with the published menus.
/// Use grouped offers to avoid expanding every possible cargo subset.
pub(crate) fn permits_main_action(
    state: &GameState, player: PlayerId, action: Action, registry: &impl ScriptRegistry,
) -> bool {
    if crate::sites::play::void_under_avatar(state, state.active_player).is_none()
        && !has_attack_obligations(state)
    {
        return true;
    }
    let offers = state.grouped_actions_with(player, registry).actions;
    if offers.contains(&Action::EndTurn) || offers.contains(&action) {
        return true;
    }
    // The menu shows representative paths and leaves the target until arrival.
    // A direct shortcut must satisfy both the movement and the target restriction.
    let Some((unit_id, Some(dest), target)) = move_attack(&action) else { return false };
    let Some(slot) = state.unit_index(unit_id) else { return false };
    if let Action::MoveByPath { path, .. } = action
        && !crate::movement::reachable_path(state, &state.units[slot], path)
    {
        return false;
    }
    let mut may_move = false;
    for offered in &offers {
        if let Some((id, Some(end), None)) = move_attack(offered)
            && id == unit_id
        {
            if dest == end {
                return target.is_none() || matches!(complies(state, &action), Some((_, Compliance::Meets)));
            }
            may_move = true;
        }
    }
    may_move && matches!(action, Action::MoveByPath { path, attack: None, .. }
        if crate::movement::route::can_extend_prefix(state, &state.units[slot], path))
}

fn obligations_here(state: &GameState, unit: &Unit) -> SmallVec<[AttackTarget; 4]> {
    let masked = unit_must_attack_mask_of_mayhem(state, unit);
    obliged_targets(state, unit, Loc { sq: unit.sq, region: unit.region }, masked)
}

pub(crate) fn permits_attack_choice(state: &GameState, unit: &Unit, target: Option<AttackTarget>) -> bool {
    let obliged = obligations_here(state, unit);
    obliged.is_empty() || target.is_some_and(|target| obliged.contains(&target))
}

/// After a move, an obliged unit must pick one of its obliged targets rather than decline.
pub(crate) fn restrict_move_attack(state: &GameState, attacker_id: u16, out: &mut Vec<Action>) {
    let Some(slot) = state.unit_index(attacker_id) else { return };
    let obliged = obligations_here(state, &state.units[slot]);
    if obliged.is_empty() {
        return;
    }
    out.retain(|action| match action {
        Action::ChooseMoveAttack { target: Some(target), .. } => obliged.contains(target),
        Action::ChooseMoveAttack { target: None, .. } => false,
        _ => true,
    });
}
