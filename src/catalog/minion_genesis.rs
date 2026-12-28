//! Catalog implementations for Minions.

use crate::cards::{CardId, Rarity};
use crate::ecs::geometry;
use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, remove_artifact_at};
use crate::effects::{
    EffectCtx, HookKind, TraceHit, bounce_minion, burrow_minion, consume_ward, deal_damage_from_effect,
    kill_unit_id,
};
use crate::catalog::cage::Landed;
use crate::catalog::forced_travel::AfterMove;
use crate::engine::{Action, strike_unit};
use crate::movement::forced::{ForcedMovement, Leg, Tail};
use crate::generated_cards::{DEMON_MINION_TYPE, GIANT_MINION_TYPE, UNDEAD_MINION_TYPE};
use crate::grid::{Loc, TerrainMasks, adjacent_area, adjacent_mask, bit, nearby_mask};
use crate::state::{GameState, PlayerId, Unit};
use crate::generated_rule_permissions::{EntryConstraint,entry_choice::{Outcome,Reach,Subject,PromptedGenesis}};
use smallvec::SmallVec;

type Choices = SmallVec<[Action; 4]>;

pub(super) fn genesis_source<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    trace: &mut Vec<TraceHit>,
) -> Option<u16> {
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::Genesis);
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, ctx.source_unit, None);
    ctx.source_unit
}

fn live_unit(state: &GameState, id: Option<u16>) -> Option<Unit> {
    id.and_then(|id| state.unit_index(id)).map(|index| state.units[index])
}

/// Outerbound: disabled while no occupied location is on an outer square.
pub(crate) fn minion_disables_unit(state: &GameState, unit: &Unit) -> bool {
    if unit.is_avatar || unit.silenced || unit.card.entry_constraint() != Some(EntryConstraint::Outerbound) {
        return false;
    }
    let wrap = state.edges_connected();
    !geometry::locations(state, unit).any(|at| adjacent_mask(at.sq, wrap).count_ones() < 4)
}

pub(crate) fn cannot_be_disabled(unit: &Unit) -> bool {
    !unit.silenced && unit.card.entry_constraint() == Some(EntryConstraint::ImmuneToDisable)
}

pub(crate) fn cast_site_override(card: CardId, terrain: &TerrainMasks) -> Option<u32> {
    matches!(card.minion_passive(),Some(crate::sites::rules::MinionPassive::SummonToAnySite))
        .then_some(terrain.land | terrain.water)
}

pub(crate) fn has_genesis(card: CardId) -> bool {
    matches!(card.entry_choice(),Some(crate::generated_rule_permissions::EntryChoice::ProhibitSpellUntilNextTurn{..}))
        || card.prompted_genesis().is_some()
}

fn targetable(state: &GameState, source: &Unit, target: &Unit) -> bool {
    target.is_alive() && state.can_target_unit(source, target)
}

fn genesis_target(state: &GameState, kind: PromptedGenesis, source: &Unit, target: &Unit) -> bool {
    let PromptedGenesis::Select {reach, select, ..} = kind else { return false };
    let subject = select.subject();
    let inside = match reach {
        Reach::Anywhere => true,
        Reach::Here=>geometry::units_share_location(state,source,target),
        Reach::Adjacent=>geometry::in_proximity(state,source,target,false),
        Reach::Nearby=>geometry::in_proximity(state,source,target,true),
    };
    inside && target.is_alive() && select.visible(state, source, target)
        && (subject==Subject::AnyUnit || !target.is_avatar)
        && match subject {
            Subject::AnyUnit | Subject::Minion => true,
            Subject::AlliedMinion => target.controller == source.controller,
            Subject::Rare=>matches!(target.card.def().rarity,Rarity::Unique|Rarity::Elite),
            Subject::Evil=>state.treats_as_evil(target,source.controller),
            Subject::Demon=>state.belongs_to(target,DEMON_MINION_TYPE),
            Subject::Giant=>state.belongs_to(target,GIANT_MINION_TYPE),
            Subject::Undead=>state.belongs_to(target,UNDEAD_MINION_TYPE),
        }
}

/// Adjacent locations in the source's region, including its own location.
fn adjacent_locations(state: &GameState, source: &Unit) -> SmallVec<[Loc; 8]> {
    let wrap = state.edges_connected();
    let terrain = state.terrain_masks();
    let mut out: SmallVec<[Loc; 8]> = SmallVec::new();
    for from in geometry::locations(state, source) {
        let mut squares = (adjacent_mask(from.sq, wrap) | bit(from.sq)) & terrain.locations(from.region);
        while squares != 0 {
            let sq = squares.trailing_zeros() as u8;
            squares &= squares - 1;
            let at = Loc { sq, region: from.region };
            if !out.contains(&at) {
                out.push(at);
            }
        }
    }
    out.sort_unstable_by_key(|at| (at.sq, at.region as u8));
    out
}

/// The legal declarations for a prompted Genesis, or `None` for other cards.
pub(crate) fn genesis_choices(state: &GameState, ctx: &EffectCtx) -> Option<Choices> {
    if !has_genesis(ctx.source_card) {
        return None;
    }
    let mut choices = Choices::new();
    if let Some(crate::generated_rule_permissions::EntryChoice::ProhibitSpellUntilNextTurn{include_minions})=ctx.source_card.entry_choice() {
        choices.extend(crate::search::spell_names().filter(|a|include_minions || !matches!(a,Action::ChooseCard{card:Some(card)} if card.def().card_type==crate::cards::CardType::Minion)));
        return Some(choices);
    }
    let Some(source) = live_unit(state, ctx.source_unit) else {
        return Some(choices);
    };
    if matches!(ctx.source_card.prompted_genesis(),Some(PromptedGenesis::AdjacentArea { .. })) {
        choices.extend(
            adjacent_locations(state, &source)
                .into_iter()
                .map(|at| Action::ChooseGenesisTarget { id: None, at: Some(at) }),
        );
        return Some(choices);
    }
    if ctx.source_card.prompted_genesis()==Some(PromptedGenesis::MayTeleportToLastKillerAndStrike) {
        for killer in &state.units {
            if killer.is_alive() && killer.killed_for_last_turn & (1 << ctx.controller) != 0 {
                for at in geometry::locations(state, killer) {
                    choices.push(Action::ChooseGenesisTarget { id: Some(killer.id), at: Some(at) });
                }
            }
        }
        if !choices.is_empty() {
            choices.push(Action::ChooseGenesisTarget { id: None, at: None });
        }
        return Some(choices);
    }
    if let Some(PromptedGenesis::MoveWeakerHere {adjacent_site,ignore_regions,may_strike})=ctx.source_card.prompted_genesis() {
        let here = Loc { sq: source.sq, region: source.region };
        let power = state.unit_power(&source);
        let adjacent = adjacent_area(source.sq, state.edges_connected());
        for target in &state.units {
            if target.is_avatar || target.id == source.id || !targetable(state, &source, target)
                || state.unit_power(target) >= power
            {
                continue;
            }
            let in_range = geometry::locations(state, target).any(|at| {
                (!ignore_regions && at.region==source.region || ignore_regions)
                    && (!adjacent_site || (adjacent & bit(at.sq)!=0 && state.sites[at.sq as usize].as_ref().is_some_and(|site| !site.is_rubble)))
            });
            if in_range {
                choices.push(Action::ChooseGenesisTarget { id: Some(target.id), at: None });
                if may_strike {
                    choices.push(Action::ChooseGenesisTarget { id: Some(target.id), at: Some(here) });
                }
            }
        }
        return Some(choices);
    }
    let Some(kind) = ctx.source_card.prompted_genesis() else {
        return Some(choices);
    };
    choices.extend(
        state
            .units
            .iter()
            .filter(|target| genesis_target(state, kind, &source, target))
            .map(|target| Action::ChooseGenesisTarget { id: Some(target.id), at: None }),
    );
    if matches!(
        kind,
        PromptedGenesis::Select { optional:true,.. }
    ) && !choices.is_empty()
    {
        choices.push(Action::ChooseGenesisTarget { id: None, at: None });
    }
    Some(choices)
}

fn disable_until_next_turn(state: &mut GameState, player: PlayerId, ids: &[u16]) {
    let mut changed = false;
    for &id in ids {
        if let Some(index) = state.unit_index(id)
            && !state.units[index].is_avatar
            && !state.unit_cannot_be_modified(&state.units[index])
        {
            let unit = &mut state.units[index];
            unit.disable_until_start = Some(unit.disable_until_start.unwrap_or(0) | (1 << player));
            changed = true;
        }
    }
    if changed {
        state.refresh_ongoing_effects();
    }
}

/// Resolve a validated Genesis declaration.
pub(crate) fn resolve_genesis(state: &mut GameState, ctx: &EffectCtx, action: Action) {
    let Action::ChooseGenesisTarget { id, at } = action else {
        return;
    };
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, ctx.source_unit, None);
    if ctx.source_card.prompted_genesis()==Some(PromptedGenesis::MayTeleportToLastKillerAndStrike) {
        if let (Some(source), Some(killer), Some(dest)) = (ctx.source_unit, id, at) {
            crate::catalog::forced_travel::queue_landing(
                state, source, dest, Some(Landed::Strike { source, target: killer }),
            );
        }
        return;
    }
    if let Some(PromptedGenesis::MoveWeakerHere {may_strike,..})=ctx.source_card.prompted_genesis() {
        if let Some(target) = id {
            pull_then_strike(state, ctx, target, may_strike && at.is_some());
        }
        return;
    }
    if let (Some(at),Some(PromptedGenesis::AdjacentArea {damage, disable})) = (at,ctx.source_card.prompted_genesis()) {
        // Hailstriker: damage and disable together, so Deathrites of the disabled do not trigger.
        let ids: SmallVec<[u16; 8]> = state
            .units
            .iter()
            .filter(|unit| !unit.is_avatar && unit.is_alive() && geometry::occupies(state, unit, at))
            .map(|unit| unit.id)
            .collect();
        deal_damage_from_effect(state, ctx, ids.iter().map(|&id| (id, damage)));
        if disable {disable_until_next_turn(state, ctx.controller, &ids);}
        return;
    }
    let Some(index) = id.and_then(|id| state.unit_index(id)) else {
        return;
    };
    let target = state.units[index];
    let Some(kind) = ctx.source_card.prompted_genesis() else {
        return;
    };
    let PromptedGenesis::Select {select, outcome, ..} = kind else { return };
    if select.ward_blocks(ctx.controller, &mut state.units[index]) {
        return;
    }
    match outcome {
        Outcome::Kill => kill_unit_id(state, target.id),
        Outcome::Ward => crate::effects::grant_ward(state, target.id),
        Outcome::Strike => {
            if let Some(source) = ctx.source_unit.filter(|&id| state.unit_index(id).is_some()) {
                strike_unit(state, source, target.id);
            }
        }
        Outcome::ReturnToHand => bounce_minion(state, target.id),
        Outcome::Disable => disable_until_next_turn(state, ctx.controller, &[target.id]),
        Outcome::Burrow => {
            burrow_minion(state, ctx.controller, target.id);
        }

    }
}

fn ability_ctx_source(state: &GameState, ctx: &EffectCtx) -> Option<Unit> {
    live_unit(state, ctx.source_unit)
}

/// Break Stealth: only a unit with a Stealth mark can pay the cost.
pub fn break_stealth_choices(
    _state: &GameState,
    unit: &Unit,
    add: &mut dyn FnMut(Option<u8>, Option<u16>),
) {
    if unit.stealth {
        add(None, None);
    }
}

fn artifact_location(state: &GameState, artifact: &crate::state::Artifact) -> Loc {
    artifact
        .carried_by
        .and_then(|id| state.unit_index(id))
        .map_or(Loc { sq: artifact.sq, region: artifact.region }, |index| Loc {
            sq: state.units[index].sq,
            region: state.units[index].region,
        })
}

fn loc_nearby(state: &GameState, source: &Unit, at: Loc) -> bool {
    let wrap = state.edges_connected();
    geometry::locations(state, source).any(|from| {
        nearby_mask(from.sq, wrap) & bit(at.sq) != 0
            && geometry::regions_at(state, from) & geometry::regions_at(state, at) != 0
    })
}

/// Aria Wraith: destroy all nearby artifacts and nearby disabled minions.
pub fn destroy_nearby(state: &mut GameState, ctx: &EffectCtx, artifacts:bool, disabled_minions:bool) {
    let Some(source) = ability_ctx_source(state, ctx) else {
        return;
    };
    let artifacts: SmallVec<[u16; 8]> = state
        .artifacts
        .iter()
        .filter(|artifact| artifacts && loc_nearby(state, &source, artifact_location(state, artifact)))
        .map(|artifact| artifact.id)
        .collect();
    let minions: SmallVec<[u16; 8]> = state
        .units
        .iter()
        .filter(|unit| {
            disabled_minions && !unit.is_avatar && unit.is_disabled() && geometry::in_proximity(state, &source, unit, true)
        })
        .map(|unit| unit.id)
        .collect();
    for id in artifacts {
        if let Some(index) = state.artifacts.iter().position(|artifact| artifact.id == id) {
            let _ = remove_artifact_at(state, index, ArtifactDestination::Cemetery, ArtifactOrder::KeepOrder);
        }
    }
    for id in minions {
        kill_unit_id(state, id);
    }
}

/// Frozen Horror: disable the other minions nearby at activation.
pub fn disable_nearby(state: &mut GameState, ctx: &EffectCtx, other:bool) {
    let Some(source) = ability_ctx_source(state, ctx) else {
        return;
    };
    let ids: SmallVec<[u16; 8]> = state
        .units
        .iter()
        .filter(|unit| {
            !unit.is_avatar && (!other || unit.id != source.id) && geometry::in_proximity(state, &source, unit, true)
        })
        .map(|unit| unit.id)
        .collect();
    disable_until_next_turn(state, ctx.controller, &ids);
}

fn succubus_targets(state: &GameState, source: &Unit) -> impl Iterator<Item = u16> {
    let ids: SmallVec<[u16; 8]> = state
        .units
        .iter()
        .filter(|target| {
            !target.is_avatar
                && target.controller != source.controller
                && geometry::in_proximity(state, source, target, false)
                && targetable(state, source, target)
        })
        .map(|target| target.id)
        .collect();
    ids.into_iter()
}

pub fn lure_choices(
    state: &GameState,
    unit: &Unit,
    add: &mut dyn FnMut(Option<u8>, Option<u16>),
) {
    for id in succubus_targets(state, unit) {
        add(None, Some(id));
    }
}

/// Abaddon Succubus: the lured enemy takes a step onto her location, then takes 2 and you heal 2.
/// The step runs as a queued movement, so walls and arrival effects apply to it.
pub fn lure_enemy(state: &mut GameState, ctx: &EffectCtx, damage:i16, heal:i16) {
    let Some(source) = ability_ctx_source(state, ctx) else {
        return;
    };
    let Some(index) = ctx.target_unit.and_then(|id| state.unit_index(id)) else {
        return;
    };
    if consume_ward(&mut state.units[index]) {
        return;
    }
    let target = state.units[index];
    let step = Loc { sq: source.sq, region: source.region };
    let lure = (!geometry::units_share_location(state, &source, &target))
        .then(|| Leg::along(state, target.id, &[step]).map(Leg::lure))
        .flatten();
    crate::catalog::forced_travel::queue(
        state,
        ForcedMovement::new(ctx.controller, lure, Tail::Travel(AfterMove::DamageAndHeal { ctx: *ctx,damage,heal })),
    );
}

fn pull_units(state: &mut GameState, ctx: &EffectCtx, target: u16) -> Option<(Unit, Unit)> {
    let source = live_unit(state, ctx.source_unit)?;
    let index = state.unit_index(target)?;
    let unit = &mut state.units[index];
    (!crate::effects::unit_ward_blocks(unit, ctx.controller)).then_some((source, *unit))
}

/// Move a targeted unit into the source's location; optionally strike it once it is there.
fn pull_then_strike(state: &mut GameState, ctx: &EffectCtx, target: u16, strike: bool) {
    let Some((source, unit)) = pull_units(state, ctx, target) else {
        return;
    };
    if !geometry::units_share_location(state, &source, &unit) {
        let open = state.terrain_masks().locations(source.region) & bit(source.sq) != 0;
        if !open || crate::movement::protected_from_forced_move(state, ctx.controller, &unit) {
            return;
        }
        let dest = Loc { sq: source.sq, region: source.region };
        let then = strike.then_some(Landed::Strike { source: source.id, target });
        crate::catalog::forced_travel::queue_landing(state, target, dest, then);
    } else if strike {
        strike_unit(state, source.id, target);
    }
}

/// Drag a targeted unit one step into the source's location as a queued movement,
/// then optionally strike it once it is there.
fn drag_then_strike(state: &mut GameState, ctx: &EffectCtx, target: u16, strike: bool) {
    let Some((source, unit)) = pull_units(state, ctx, target) else {
        return;
    };
    let step = Loc { sq: source.sq, region: source.region };
    let drag = (!geometry::units_share_location(state, &source, &unit))
        .then(|| Leg::along(state, target, &[step]))
        .flatten();
    let ctx = EffectCtx { target_unit: Some(target), ..*ctx };
    crate::catalog::forced_travel::queue(
        state,
        ForcedMovement::new(ctx.controller, drag, Tail::Travel(AfterMove::StrikeOnArrival { ctx, strike })),
    );
}

fn can_tap_for_cost(state: &GameState, unit: &Unit) -> bool {
    !unit.tapped
        && (unit.entered_turn != state.turn
            || state.unit_keywords(unit).has(crate::cards::Keywords::CHARGE))
}

pub fn drag_choices(
    state: &GameState,
    unit: &Unit,
    may_strike:bool, add: &mut dyn FnMut(Option<u8>, Option<u16>),
) {
    if !can_tap_for_cost(state, unit) {
        return;
    }
    for target in &state.units {
        if target.id != unit.id
            && geometry::in_proximity(state, unit, target, false)
            && targetable(state, unit, target)
        {
            // A chosen square records the optional strike on arrival.
            add(None, Some(target.id));
            if may_strike {add(Some(unit.sq), Some(target.id));}
        }
    }
}

/// Gloam Toads: tap to drag in an adjacent unit and optionally strike it on arrival.
pub fn tap_drag(state: &mut GameState, ctx: &EffectCtx, may_strike:bool) {
    let (Some(source), Some(target)) = (ctx.source_unit, ctx.target_unit) else {
        return;
    };
    crate::effects::tap_unit_id(state, source);
    drag_then_strike(state, ctx, target, may_strike && ctx.target_sq.is_some());
}
