pub(crate) mod magic;
pub(crate) mod projectile;
pub(crate) mod site;
pub(crate) mod site_attack;
mod split;
pub(crate) mod strike_modifiers;

use crate::game::ActionError;
use crate::cards::{CardId, Keywords};
use crate::ecs::frame::{DecisionId, FrameId};
use crate::ecs::geometry;
use crate::generated_rule_permissions::BattleRule;
use crate::grid::{Loc, Region, NUM_SQUARES, adjacent_mask, bit, nearby_mask};
use crate::combat::magic::{self as combat_magic, PaidResponse};
use crate::slots::Slots;
use crate::state::{GameState, PerUnit, PlayerId, Unit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum AttackTarget {
    Unit(u16),
    UnitAt { unit_id: u16, at: Loc },
    /// Attack the site at the attacker's anchor.
    Site,
    SiteAt(u8),
}

pub(crate) fn can_move_or_attack(state: &GameState, player: PlayerId, unit: &Unit) -> bool {
    unit.controller == player && state.can_pay_tap_cost(unit)
}

pub(crate) fn unit_target_allowed(
    state: &GameState,
    attacker: &Unit,
    at: Loc,
    target: &Unit,
) -> bool {
    attack_permitted(state,attacker,at,target,false)
}

pub(crate) fn attack_permitted(
    state: &GameState,
    attacker: &Unit,
    at: Loc,
    target: &Unit,
    allies: bool,
) -> bool {
    if attacker.id == target.id
        || (!allies && target.controller == attacker.controller)
        || crate::catalog::identity_control::truce_blocks(
            state,
            attacker.controller,
            target.controller,
        )
        || !geometry::occupies(state, target, at)
        || crate::abilities_layer::has_active_rule(state, attacker, |card| {
            card.battle_rule() == Some(BattleRule::ForbidAttackAndDefense)
        })
        || crate::turn::aura::blocks_combat(state, at)
    {
        return false;
    }
    if !state.can_see_unit(attacker, target) {
        return false;
    }
    if crate::catalog::sites_auras::dome_protects_unit(state, target)
        || crate::catalog::minion_restrictions::white_hart_protects_unit(state, target)
    {
        return false;
    }
    if at.region == Region::Surface && state.unit_keywords(target).has(Keywords::AIRBORNE) {
        let mut arriving = *attacker;
        if !geometry::occupies(state, &arriving, at) {
            arriving.carried_by = None;
        }
        return state.unit_keywords(&arriving).has(Keywords::AIRBORNE);
    }
    true
}

pub(crate) fn site_target_allowed(state: &GameState, attacker: &Unit, at: Loc) -> bool {
    state
        .sites
        .get(at.sq as usize)
        .and_then(Option::as_ref)
        .is_some_and(|site| {
            !site.is_rubble
                && site.controller != attacker.controller
                && !crate::catalog::identity_control::truce_blocks(state, attacker.controller, site.controller)
        })
        && (at.region == Region::Surface
            || (matches!(at.region, Region::Underground | Region::Underwater)
                && crate::catalog::minion_restrictions::subsurface_site_attackable(state, at.sq)))
        && !state.unit_keywords(attacker).has(Keywords::CANNOT_ATTACK_SITES)
        && !crate::catalog::sites_auras::dome_protects_site(state, at.sq)
        && !crate::catalog::minion_restrictions::white_hart_protects_location(state, at)
        && !crate::turn::aura::blocks_combat(state, at)
}

pub(crate) fn attack_location(
    state: &GameState, attacker: &Unit, anchor: Loc, target: AttackTarget,
) -> Option<Loc> {
    let placed = geometry::at_anchor(attacker, anchor);
    match target {
        AttackTarget::Unit(id) | AttackTarget::UnitAt { unit_id: id, .. } => {
            let unit = &state.units[state.unit_index(id)?];
            let mut locations = geometry::locations(state, &placed)
                .filter(|&at| unit_target_allowed(state, attacker, at, unit));
            if let AttackTarget::UnitAt { at, .. } = target {
                locations.find(|&location| location == at)
            } else {
                let at = locations.next()?;
                locations.next().is_none().then_some(at)
            }
        }
        AttackTarget::Site | AttackTarget::SiteAt(_) => {
            let sq = match target {
                AttackTarget::SiteAt(sq) => sq,
                _ => anchor.sq,
            };
            // Each part of a larger attacker has the region of its own square.
            geometry::locations(state, &placed)
                .filter(|at| at.sq == sq && site_target_allowed(state, attacker, *at))
                .min_by_key(|at| at.region != Region::Surface)
        }
    }
}

pub(crate) fn attack_targets<'a>(
    state: &'a GameState, attacker: &'a Unit, anchor: Loc,
) -> impl Iterator<Item = AttackTarget> + 'a {
    let placed = geometry::at_anchor(attacker, anchor);
    let units = state.units.iter().filter(move |unit| {
        unit.controller != attacker.controller
            && (attacker.footprint.is_some() || geometry::occupies(state, unit, anchor))
    }).flat_map(move |unit| {
        let choices = || geometry::locations(state, &placed)
            .filter(move |&at| unit_target_allowed(state, attacker, at, unit));
        let explicit = placed.footprint.is_some() && choices().take(2).count() > 1;
        choices().map(move |at| if explicit {
            AttackTarget::UnitAt { unit_id: unit.id, at }
        } else {
            AttackTarget::Unit(unit.id)
        })
    });
    let sites = geometry::locations(state, &placed)
        .filter(move |&at| site_target_allowed(state, attacker, at))
        .map(move |at| if at.sq == anchor.sq { AttackTarget::Site } else { AttackTarget::SiteAt(at.sq) });
    units.chain(sites)
}

pub(crate) fn target_allowed(
    state: &GameState, attacker: &Unit, at: Loc, target: AttackTarget,
) -> bool {
    attack_location(state, attacker, at, target).is_some()
}

use crate::damage::prevention::{Impact, advance_prevention, choose_prevention, prevention_choices};
use crate::effects::{HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, Picks, PromptReply, check_state_based_with, ResponseTarget, CemeteryCard};
use crate::movement::{MovePath, Walk, shortest_path};
use crate::stackvec::StackVec;
use smallvec::SmallVec;
use crate::state::Phase;

/// Units that may still join a fight, by live ID.
type Options = SmallVec<[u16; 8]>;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
enum Response {
    ChooseMoveAttack,
    BeforeDefense { wisp: bool },
    DodgeRoll { wisp: bool, spell: PaidResponse },
    AfterDefense,
    CastingValor { defender_id: u16, spell: PaidResponse },
    Intercept { options: Options },
    Defend { options: Options },
    DefendRoute { unit_id: u16 },
    Stay,
    StayBeforeNextDefender,
    Britomart { cost: u8, selected: Option<crate::catalog::britomart::Rescue> },
    Allocate { first_strike: bool, remaining: i16 },
    AssignLance { artifact_id: u16, first_strike: bool },
    PreventDamage { chooser: PlayerId },
    /// Interrogator: the struck player may pay 3 life instead of a draw.
    Interrogate { payer: PlayerId, life:i16 },
    /// Men of Leng: the fight waits for a random discard, which has its own prompt.
    AwaitDiscard { victim: PlayerId },
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub(crate) enum AttackTrigger {
    #[cfg_attr(feature = "serde", serde(rename = "Baldassare"))]
    Plunder(#[cfg_attr(feature = "serde", serde(skip))] usize),
    #[cfg_attr(feature = "serde", serde(rename = "SirKay"))]
    UntapAgainstWeaker,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Battle {
    #[cfg_attr(feature="serde", serde(skip_serializing_if="std::ops::Not::not"))]
    allied_target: bool,
    /// Capture every source at declaration, before responses can change the board.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "SmallVec::is_empty"))]
    attack_triggers: SmallVec<[(CardId, AttackTrigger); 1]>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    multiple: Option<Box<MultipleTargets>>,
    attacker: Option<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    combat_site: Option<u32>,
    attacker_player: PlayerId,
    target: Option<AttackTarget>,
    at: Loc,
    defenders: SmallVec<[u16; 12]>,
    /// Remaining group, including passenger relationships at declaration time,
    /// while the controller chooses the next defender's route.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    defense_queue: Option<Box<DefenseQueue>>,
    target_stays: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    retention_decided: bool,
    assignments: SmallVec<[(u16, i16); 4]>,
    /// Unit shares receiving each active Lance, in bearer equipment order.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "SmallVec::is_empty"))]
    lance_targets: SmallVec<[u16; 2]>,
    /// The part of the attacker's strike assigned to a defending site.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "is_zero"))]
    site_share: i16,
    first_strikers: SmallVec<[u16; 4]>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    strike_pass: Option<Box<StrikePass>>,
    response: Response,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    interception: bool,
    /// Only an attack creates attacker and defender roles (Codex, Fight).
    /// Interception and effects that say "fight" use the same strike machinery.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    declared_attack: bool,
    /// A spell started this fight and continues once it ends.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    then_spell: bool,
    combat_frame: CombatFrame,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct CombatFrame {
    id: FrameId,
    decision: Option<DecisionId>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum EvasionReturn {
    DodgeRoll { wisp: bool, spell: PaidResponse },
    Wisp,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub(crate) enum Continuation {
    FinishAttackTriggers { battle: Battle },
    AfterAttackDraws(Battle),
    FinishDodgeRoll {
        battle: Battle,
        wisp: bool,
        spell: PaidResponse,
        moved: Option<Loc>,
    },
    DodgeRollAfterFire {
        battle: Battle,
        wisp: bool,
        spell: PaidResponse,
        dest: Loc,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        from: Option<Loc>,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "crate::movement::CrossingDamage::is_empty"))]
        crossings: crate::movement::CrossingDamage,
    },
    EvasionArrival {
        battle: Battle,
        after: EvasionReturn,
        dest: Loc,
        #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
        relocation: Option<Box<crate::movement::RelocationHooks>>,
    },
    NormalStrike(Battle),
    FinishStrikePass { battle: Battle, first_strike: bool },
    FinishSpellFight,
    Defend(Box<Defense>),
    AfterDefense(Battle),
}

impl Continuation {
    pub(crate) fn finish_canceled(&self, state: &mut GameState) {
        match self {
            Self::FinishDodgeRoll { spell, .. }
            | Self::DodgeRollAfterFire { spell, .. }
            | Self::EvasionArrival { after: EvasionReturn::DodgeRoll { spell, .. }, .. } => {
                spell.finish(state);
            }
            _ => {}
        }
    }

    pub(crate) fn suspended_draw_frame(&self) -> Option<FrameId> {
        match self {
            Self::FinishDodgeRoll { battle, moved: None, .. }
            | Self::AfterAttackDraws(battle) => Some(battle.suspended_frame()),
            _ => None,
        }
    }

    fn settle_then_resume<const TRACE: bool, R: ScriptRegistry>(
        self,
        owner: FrameId,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if state.death_flow.is_some() {
            crate::resolution::death::suspend_combat(state, owner, self);
        } else {
            self.resume::<TRACE, R>(state, registry, trace);
        }
    }

    fn evade(
        state: &mut GameState,
        battle: Battle,
        after: EvasionReturn,
        from: Loc,
        dest: Loc,
    ) -> Self {
        let relocation = battle.target_unit()
            .filter(|&id| state.unit_index(id).is_some_and(|slot| {
                let unit = &state.units[slot];
                (unit.sq, unit.region) == (dest.sq, dest.region)
            }))
            .and_then(|id| crate::movement::RelocationHooks::for_step(state, id, from, dest, true))
            .map(Box::new);
        Self::EvasionArrival {
            battle,
            after,
            dest,
            relocation,
        }
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if state.phase == Phase::Over {
            self.finish_canceled(state);
            return;
        }
        match self {
            Self::AfterAttackDraws(battle) => {
                if let Some(i) = battle.attacker.and_then(|id| state.unit_index(id)) {
                    let attacker = state.units[i];
                    if battle.can_continue(state, &attacker) {
                        check_defense::<TRACE, R>(state, battle, attacker, true, registry, trace);
                    }
                }
            }
            Self::FinishAttackTriggers { battle } => {
                finish_attack_triggers::<TRACE, R>(state, battle, registry, trace)
            }
            Self::DodgeRollAfterFire { battle, wisp, spell, dest, from, mut crossings } => {
                let owner = battle.suspended_frame();
                if crossings.advance::<TRACE, R>(state, registry, trace) {
                    crate::resolution::death::suspend_combat(
                        state, owner, Self::DodgeRollAfterFire { battle, wisp, spell, dest, from, crossings },
                    );
                    return;
                }
                let from = from.unwrap_or(battle.at);
                Self::evade(state, battle, EvasionReturn::DodgeRoll { wisp, spell }, from, dest)
                    .resume::<TRACE, R>(state, registry, trace);
            }
            Self::EvasionArrival { mut battle, after, dest, mut relocation } => {
                let owner = battle.suspended_frame();
                if let Some(hooks) = relocation.as_mut() {
                    if hooks.advance::<TRACE, R>(state, registry, trace) {
                        crate::resolution::death::suspend_combat(
                            state, owner, Self::EvasionArrival { battle, after, dest, relocation },
                        );
                        return;
                    }
                    if !crate::resolution::death::wait_for_arrival(state) {
                        check_state_based_with::<TRACE, R>(state, registry, trace);
                    }
                }
                let next = match after {
                    EvasionReturn::DodgeRoll { wisp, spell } => {
                        Self::FinishDodgeRoll { battle, wisp, spell, moved: Some(dest) }
                    }
                    EvasionReturn::Wisp => {
                        battle.follow_target(state);
                        Self::FinishAttackTriggers { battle }
                    }
                };
                next.settle_then_resume::<TRACE, R>(owner, state, registry, trace);
            }
            Self::FinishDodgeRoll { mut battle, wisp, spell, moved } => {
                if let Some(dest) = moved
                    && let Some(id) = battle.target_unit()
                {
                    crate::catalog::vaults::stopped::<TRACE>(state, id, battle.at, dest, trace);
                    if let Some(draw) = state.declared_draw.as_mut() {
                        draw.suspend(crate::resolution::declared_draw::Continuation::Combat(Box::new(
                            Self::FinishDodgeRoll { battle, wisp, spell, moved: None },
                        )));
                        return;
                    }
                }
                battle.follow_target(state);
                spell.finish(state);
                // The paid Dodge Roll still owns the attack continuation.
                if spell.copy_caster.is_none() {
                    offer_attack_responses::<TRACE, R>(state, battle, wisp, registry, trace);
                }
            }
            Self::FinishStrikePass { battle, first_strike } => {
                finish_pass::<TRACE, R>(state, battle, first_strike, registry, trace)
            }
            Self::NormalStrike(battle) => {
                start_pass::<TRACE, R>(state, battle, false, registry, trace)
            }
            Self::FinishSpellFight => crate::catalog::special_actions::fight_done::<TRACE, R>(state, registry, trace),
            Self::Defend(defense) => defense.resume::<TRACE, R>(state, registry, trace),
            Self::AfterDefense(battle) => offer_defense_responses::<TRACE, R>(state, battle, registry, trace),
        }
    }
}

/// The battle resolves the evading unit's own arrival. Those it carries arrive once it settles.
fn queue_passengers(state: &mut GameState, evader: u16, mut moves: crate::movement::ForcedMoves) {
    moves.retain(|(unit, _)| unit.id != evader);
    crate::catalog::forced_travel::queue_arrivals(state, moves);
}

/// A movement trigger can finish a death after the optional attack opened.
/// Only the move decision depends on the mover still being present.
pub(crate) fn close_missing_mover(state: &mut GameState) {
    if state.battle.as_ref().is_some_and(|battle| {
        matches!(battle.response, Response::ChooseMoveAttack)
            && battle.attacker.and_then(|id| state.unit_index(id)).is_none()
    }) {
        cancel(state);
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    if let Some(battle) = state.battle.take()
        && let Response::DodgeRoll { spell, .. } | Response::CastingValor { spell, .. } = battle.response
    {
        spell.finish(state);
    }
}

// All victims are declared before responses. Each gets its own defense
// window, then the surviving fighters share one strike pass.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct MultipleTargets {
    victims: Vec<u16>,
    current: usize,
    fighters: Vec<u16>,
}

fn attack_limit(state: &GameState, attacker: &Unit) -> usize {
    crate::abilities_layer::active_rule(state, attacker, |card| match card.battle_rule() {
        Some(BattleRule::AttackUnits { limit }) => Some(limit),
        _ => None,
    }).unwrap_or(1)
}

impl Battle {
    fn additional_targets<'a>(&'a self, state: &'a GameState, attacker: &'a Unit)
        -> impl Iterator<Item = AttackTarget> + 'a
    {
        let limit = attack_limit(state, attacker);
        state.units.iter().filter(move |u| {
            self.multiple.as_ref().is_some_and(|m| m.victims.len() < limit && !m.victims.contains(&u.id))
                && unit_target_allowed(state, attacker, self.at, u)
        }).map(|u| AttackTarget::Unit(u.id))
    }

    fn suspended_frame(&self) -> FrameId {
        assert!(self.combat_frame.decision.is_none(), "combat decision already consumed");
        self.combat_frame.id
    }

    fn new(state: &mut GameState, attacker: Unit, target: Option<AttackTarget>, response: Response) -> Self {
        let at = Loc { sq: attacker.sq, region: attacker.region };
        Self::with_source(state, Some(attacker.id), attacker.controller, at, target, response)
    }

    fn with_source(state: &mut GameState, attacker: Option<u16>, attacker_player: PlayerId, at: Loc,
        target: Option<AttackTarget>, response: Response) -> Self {
        Self {
            attacker, attacker_player, at, target,
            allied_target:false,
            attack_triggers: SmallVec::new(),
            combat_site: None,
            multiple: None,
            defenders: SmallVec::new(),
            defense_queue: None,
            target_stays: true,
            retention_decided: false,
            assignments: SmallVec::new(),
            lance_targets: SmallVec::new(),
            site_share: 0,
            first_strikers: SmallVec::new(),
            strike_pass: None,
            interception: matches!(response, Response::Intercept { .. }),
            response,
            declared_attack: false,
            then_spell: false,
            combat_frame: CombatFrame {
                id: state.frame_ids.allocate_frame().expect("available combat frame ID"),
                decision: None,
            },
        }
    }

    pub(crate) fn attack(&self) -> Option<(u16, AttackTarget, Loc)> {
        Some((self.attacker?, self.target?, self.at))
    }

    pub(crate) fn intercept_mover(&self) -> Option<u16> {
        matches!(self.response, Response::Intercept { .. }).then_some(self.attacker?)
    }

    pub(crate) fn choosing_defense_route(&self) -> bool {
        matches!(self.response, Response::DefendRoute { .. })
    }

    pub(crate) fn player(&self) -> PlayerId {
        match self.response {
            Response::BeforeDefense { .. } | Response::DodgeRoll { .. }
            | Response::AfterDefense | Response::CastingValor { .. }
            | Response::Intercept { .. } | Response::Defend { .. } | Response::DefendRoute { .. }
            | Response::Stay | Response::StayBeforeNextDefender => {
                1 - self.attacker_player
            }
            Response::ChooseMoveAttack | Response::Britomart { .. }
            | Response::Allocate { .. } | Response::AssignLance { .. } => self.attacker_player,
            Response::PreventDamage { chooser } => chooser,
            Response::Interrogate { payer, .. } => payer,
            Response::AwaitDiscard { victim } => victim,
        }
    }

    fn can_continue(&self, state: &GameState, attacker: &Unit) -> bool {
        !attacker.is_disabled() && attacker.controller == self.attacker_player
            && geometry::occupies(state, attacker, self.at)
    }

    fn britomart_at(&self, state: &GameState) -> Option<Unit> {
        let attacker = state.units[state.unit_index(self.attacker?)?];
        (matches!(attacker.card.interaction(),Some(crate::generated_rule_permissions::Interaction::ReplaceAttackWithRescue{..}))
            && attacker.controller == self.attacker_player
            && !attacker.silenced
            && !attacker.is_disabled()
            && geometry::occupies(state, &attacker, self.at)
            && site_target_allowed(state, &attacker, self.at))
            .then_some(attacker)
    }

    fn target_unit(&self) -> Option<u16> {
        match self.target {
            Some(AttackTarget::Unit(id) | AttackTarget::UnitAt { unit_id: id, .. }) => Some(id),
            _ => None,
        }
    }

    /// The original target must still be legal after both the attack triggers
    /// and the defense window. A unit that defended only needs to have arrived.
    fn original_target_legal(&self, state: &GameState, attacker: Option<&Unit>) -> bool {
        match self.target {
            Some(AttackTarget::Unit(id) | AttackTarget::UnitAt { unit_id: id, .. }) => {
                let Some(slot) = state.unit_index(id) else { return false };
                let target = &state.units[slot];
                match attacker {
                    Some(unit) => attack_permitted(state, unit, self.at, target, self.allied_target),
                    None => site::legal(state, self.attacker_player, target, self.at),
                }
            }
            Some(AttackTarget::Site | AttackTarget::SiteAt(_)) => {
                attacker.is_some_and(|unit| site_target_allowed(state, unit, self.at))
            }
            None => false,
        }
    }

    /// A target evades only by leaving every location the attacker occupies
    /// (FAQ, Wills-o'-the-Wisp). Until then the attack continues where it went.
    fn follow_target(&mut self, state: &GameState) {
        let unit = |id| state.unit_index(id).map(|slot| &state.units[slot]);
        let (Some(attacker), Some(target)) = (self.attacker.and_then(unit), self.target_unit().and_then(unit)) else { return };
        if !geometry::occupies(state, target, self.at)
            && let Some(at) = geometry::locations(state, attacker)
                .find(|&at| attack_permitted(state, attacker, at, target, self.allied_target))
        {
            self.at = at;
        }
    }

    fn attacked_ally(&self, state: &GameState) -> Option<Unit> {
        let unit = state.units[state.unit_index(self.target_unit()?)?];
        (unit.controller == 1 - self.attacker_player && geometry::occupies(state, &unit, self.at)).then_some(unit)
    }

    fn defender(&self, state: &GameState, id: u16) -> Option<usize> {
        let index = state.unit_index(id)?;
        let unit = &state.units[index];
        (self.defenders.contains(&id)
            && unit.controller == 1 - self.attacker_player
            && geometry::occupies(state, unit, self.at)
            && !unit.marked_for_death)
            .then_some(index)
    }

    fn arrived(&self, state: &GameState) -> Slots {
        self.defenders.iter().filter_map(|&id| self.defender(state, id)).collect()
    }

    fn fighters(&self, state: &GameState) -> PerUnit<u16> {
        let target = self.target_unit().filter(|_| self.target_stays);
        // A large mover can share different locations with its interceptors.
        let mover = self.attacker.filter(|_| self.interception)
            .and_then(|id| state.unit_index(id)).map(|index| &state.units[index]);
        let mut active = PerUnit::new();
        for id in self.defenders.iter().copied().chain(target) {
            if state.unit_index(id).is_some_and(|index| {
                let unit = &state.units[index];
                match mover {
                    Some(mover) => interception_location(state, mover, unit).is_some(),
                    None => geometry::occupies(state, unit, self.at),
                }
            }) {
                active.push(id);
            }
        }
        active
    }
}

/// The response payload holds the legal domain. Defend in particular accepts
/// checked subsets of its masks beyond the shortcuts returned by enumeration.
fn publish(state: &mut GameState, mut battle: Battle) {
    let frame = &mut battle.combat_frame;
    assert!(frame.decision.is_none(), "previous combat decision still open");
    frame.decision = Some(state.frame_ids.allocate_decision().expect("available combat decision ID"));
    state.battle = Some(Box::new(battle));
}

fn take_response(state: &mut GameState) -> Battle {
    let mut battle = *state.battle.take().expect("combat response pending");
    battle.combat_frame.decision.take().expect("combat decision pending");
    battle
}

pub(crate) fn publish_dodge_roll(state: &mut GameState, battle: Battle) {
    debug_assert!(matches!(battle.response, Response::DodgeRoll { .. }));
    publish(state, battle);
}

pub(crate) fn finish_valor_cast<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    battle: Battle,
    resolve: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Response::CastingValor { defender_id, spell } = battle.response else {
        unreachable!("Valor cast owns a defense");
    };
    spell.finish(state);
    if state.phase != Phase::Over {
        if resolve {
            apply_valor(state, &battle, defender_id);
        }
        check_state_based_with::<TRACE, R>(state, registry, trace);
        let owner = battle.suspended_frame();
        Continuation::AfterDefense(battle).settle_then_resume::<TRACE, R>(owner, state, registry, trace);
    }
}

fn apply_valor(state: &mut GameState, battle: &Battle, defender_id: u16) {
    let Response::CastingValor{spell,..}=battle.response else {return};
    let Some(BattleRule::BoostDefender{power})=spell.card.battle_rule() else {return};
    if let Some(index) = battle.defender(state, defender_id)
        && !state.unit_cannot_be_modified(&state.units[index])
    {
        let unit = &mut state.units[index];
        unit.temp_power = unit.temp_power.saturating_add(power);
    }
}

pub(crate) fn copy_response_magic<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    caster: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    match &mut battle.response {
        Response::DodgeRoll { spell, .. } => {
            spell.copy_caster = Some(caster);
            if battle.attacked_ally(state).is_some() {
                publish_dodge_roll(state, battle);
            }
        }
        Response::CastingValor { defender_id, .. } => {
            let defender_id = *defender_id;
            apply_valor(state, &battle, defender_id);
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        _ => unreachable!("Orb copies a paid combat spell"),
    }
}

pub(crate) fn finish_dodge_roll_cast<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    battle: Battle,
    resolve: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if resolve && state.phase != Phase::Over && battle.attacked_ally(state).is_some() {
        publish_dodge_roll(state, battle);
        return;
    }
    let Response::DodgeRoll { wisp, spell } = battle.response else {
        unreachable!("Dodge Roll cast owns an attack");
    };
    Continuation::FinishDodgeRoll { battle, wisp, spell, moved: None }
        .resume::<TRACE, R>(state, registry, trace);
}

/// Whether `unit` could reach `at` with Move and Attack (its range of motion).
pub(crate) fn in_range_of_motion(state: &GameState, unit: &Unit, at: Loc) -> bool {
    can_move_or_attack(state, unit.controller, unit)
        && (geometry::occupies(state, unit, at)
            || defense_destinations(state, unit, at, state.terrain_masks()).next().is_some())
}

fn defense_destinations(
    state: &GameState, unit: &Unit, destination: Loc, terrain: crate::grid::TerrainMasks,
) -> impl Iterator<Item = Loc> + use<> {
    let masks = crate::movement::destinations(state, unit, terrain);
    let mut destinations = StackVec::<Loc, { NUM_SQUARES * 4 }>::new();
    if unit.footprint.is_none() {
        // Free steps extend the walk beyond the unit's movement allowance.
        let surface = bit(unit.sq) | masks[Region::Surface as usize];
        if masks[destination.region as usize] & bit(destination.sq) != 0
            || ((crate::catalog::minion_restrictions::has_free_steps(state, unit)
                || crate::catalog::site_triggers::updraft_ridge_in(state, unit, surface)
                || crate::catalog::artifacts_avatars::undead_in_arcade_row(state, unit))
                && shortest_path(state, unit, destination).is_some())
        {
            destinations.push(destination);
        }
    } else {
        for (region, squares) in [Region::Surface, Region::Underground, Region::Underwater, Region::Void]
            .into_iter().zip(masks)
        {
            for sq in geometry::squares(squares) {
                let anchor = Loc { sq, region };
                if geometry::occupies(state, &geometry::at_anchor(unit, anchor), destination) {
                    destinations.push(anchor);
                }
            }
        }
    }
    {
        let mut index = 0;
        std::iter::from_fn(move || {
            let at = destinations.get(index).copied()?;
            index += 1;
            Some(at)
        })
    }
}

// Codex, Movement Paths for Defending. A defender must end at the attack,
// ignoring triggers, but may take a detour. For large units the destination
// anchor alone does not describe the final footprint.
fn defense_route_reaches(state: &GameState, unit: &Unit, path: MovePath, at: Loc) -> bool {
    match path.destination() {
        Some(dest) => geometry::occupies(state, &crate::movement::along_path(unit, dest, path), at),
        None => geometry::occupies(state, unit, at),
    }
}

/// The listed routes, and whether there are no others.
fn defense_routes(state: &GameState, unit: &Unit, at: Loc) -> (SmallVec<[MovePath; 2]>, bool) {
    let mut routes = SmallVec::new();
    if geometry::occupies(state, unit, at) {
        routes.push(MovePath::default());
    }
    let complete = crate::movement::offer_paths(state, unit, state.terrain_masks(), state.movement_range(unit), |path| {
        if defense_route_reaches(state, unit, path, at) && crate::movement::reachable_path(state, unit, path) {
            routes.push(path);
        }
    });
    (routes, complete)
}

/// The units that can still join the defenders who have arrived.
fn more_defenders(state: &GameState, source: Option<&Unit>, battle: &Battle) -> Options {
    if let Some(attacker) = source
        && battle.target_unit().is_some()
        && state.unit_keywords(attacker).has(Keywords::CANNOT_BE_DEFENDED)
    {
        return Options::new();
    }
    if battle
        .target_unit()
        .is_some_and(|id| {
            state.unit_index(id).is_some_and(|slot| {
                crate::catalog::sites_auras::sphere_blocks_defend(state, &state.units[slot])
            })
        })
    {
        return Options::new();
    }

    let player = 1 - battle.attacker_player;
    let terrain = state.terrain_masks();
    // A passenger can still join a carrier that has already arrived.
    let arrived = battle.arrived(state);
    let mut ready = arrived.clone();
    let mut riders = Slots::default();
    for (slot, unit) in state.units.iter().enumerate() {
        if Some(unit.id) == battle.target_unit()
            || battle.defenders.contains(&unit.id)
            || battle.multiple.as_ref().is_some_and(|m| m.victims.contains(&unit.id) || m.fighters.contains(&unit.id))
            || !can_move_or_attack(state, player, unit)
            || source.is_some_and(|attacker| !state.sees_past_stealth(unit.id, player, attacker))
        {
            continue;
        }
        let keywords = state.unit_keywords(unit);
        if keywords.has(Keywords::CANNOT_DEFEND) {
            continue;
        }
        if unit.carried_by.is_some() {
            riders.insert(slot);
        } else if geometry::occupies(state, unit, battle.at)
            || (!keywords.has(Keywords::CANNOT_MOVE_TO_DEFEND)
                && defense_destinations(state, unit, battle.at, terrain).next().is_some())
        {
            ready.insert(slot);
        }
    }
    // A passenger can defend only when its carrier can join it.
    let joining = state.realm.with_riders(&ready, |slot| riders.contains(slot));
    joining.iter().filter(|&slot| !arrived.contains(slot)).map(|slot| state.units[slot].id).collect()
}

/// Whether every passenger among these units joins with its carrier, or after it.
fn carriers_join(state: &GameState, battle: &Battle, units: &[u16]) -> bool {
    units.iter().filter_map(|&id| state.live_unit(id)?.carried_by).all(|carrier| {
        units.contains(&carrier)
            || (battle.defenders.contains(&carrier) && battle.defender(state, carrier).is_some())
    })
}

/// A group has no arrival order. It may commit a carrier with its passengers
/// or any number of units defending in place. Otherwise, the player must make
/// the first move before deciding who follows.
fn unordered_defense(state: &GameState, battle: &Battle, units: &[u16]) -> bool {
    let independent = || units.iter().filter_map(|&id| state.live_unit(id)).filter(|unit| unit.carried_by.is_none());
    independent().nth(1).is_none() || independent().all(|unit| geometry::occupies(state, &unit, battle.at))
}

/// Whether choosing this defender leaves the route or another defender to choose.
fn more_to_decide(state: &GameState, battle: &Battle, options: &[u16], chosen: u16) -> bool {
    options.len() > 1 || state.live_unit(chosen).is_some_and(|unit| !geometry::occupies(state, &unit, battle.at))
}

pub(crate) fn hunt_attack<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    id: u16,
    target: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let (Some(i), Some(j)) = (state.unit_index(id), state.unit_index(target)) else {
        return;
    };
    let attacker = state.units[i];
    let at = Loc {
        sq: attacker.sq,
        region: attacker.region,
    };
    if !attacker.is_alive()
        || !state.units[j].is_alive()
        || !attack_permitted(state, &attacker, at, &state.units[j], true)
    {
        return;
    }
    note_attack(state, i);
    let mut battle = Battle::new(
        state,
        attacker,
        Some(AttackTarget::Unit(target)),
        Response::Stay,
    );
    battle.allied_target = true;
    declare_attack::<TRACE, R>(state, i, battle, registry, trace);
}

/// Remember that this unit has made an attack this turn, however the attack was chosen.
fn note_attack(state: &mut GameState, index: usize) {
    crate::catalog::borrowed_abilities::on_attack_declared(state, index);
    state.units[index].turn_actions |= Unit::ATTACKED;
}

pub(crate) fn begin_attack<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    index: usize,
    target: AttackTarget,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    note_attack(state, index);
    let attacker = state.units[index];
    let anchor = Loc { sq: attacker.sq, region: attacker.region };
    let Some(at) = attack_location(state, &attacker, anchor, target) else { return };
    let mut battle = Battle::new(state, attacker, Some(target), Response::Stay);
    battle.at = at;
    declare_attack::<TRACE, R>(state, index, battle, registry, trace);
}

fn declare_attack<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    index: usize,
    mut battle: Battle,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    battle.declared_attack = true;
    let attacker = state.units[index];
    if battle.multiple.is_none() && attack_limit(state, &attacker) > 1
        && let Some(first) = battle.target_unit()
    {
        battle.multiple = Some(Box::new(MultipleTargets { victims: vec![first], ..Default::default() }));
        if battle.additional_targets(state, &attacker).next().is_some() {
            battle.response = Response::ChooseMoveAttack;
            publish(state, battle);
            return;
        }
    }
    let target_unit = battle.target_unit().and_then(|id| state.unit_index(id)).map(|slot| state.units[slot]);
    for source in crate::abilities_layer::trigger_sources(state, &attacker) {
        if let Some(trigger) = source.attack_trigger(|| target_unit.is_some_and(|target| {
            !target.is_avatar && state.unit_power(&target) < state.unit_power(&attacker)
        })) {
            battle.attack_triggers.push((source, trigger));
        }
    }
    if let Some(target) = &target_unit {
        crate::catalog::minion_drags::on_attack_declared(state, attacker.id, target.id);
    }
    let wisp = target_unit.is_some_and(|target| {
        crate::abilities_layer::has_active_rule(state, &target, |card| {
            card.battle_rule() == Some(BattleRule::TeleportWhenAttackedNearby)
        })
    });
    if let Some(target) = &target_unit {
        crate::catalog::minion_flights::on_attacked(state, attacker.controller, target);
    }
    offer_attack_responses::<TRACE, R>(state, battle, wisp, registry, trace);
}

fn offer_attack_responses<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, mut battle: Battle, wisp: bool,
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    if let Some(unit) = battle.attacked_ally(state) {
        let wisp = wisp && !unit.is_disabled()
            && evasion_destinations(state, &unit, true).next().is_some();
        if wisp
            || combat_magic::attack_responses(state, unit.controller).next().is_some()
            || crate::catalog::minion_drags::witherwing_heroes(state, &unit).next().is_some()
        {
            battle.response = Response::BeforeDefense { wisp };
            publish(state, battle);
            return;
        }
    }
    finish_attack_triggers::<TRACE, R>(state, battle, registry, trace);
}

fn evasion_destinations(state: &GameState, unit: &Unit, teleport: bool) -> impl Iterator<Item = Loc> + use<> {
    let terrain = state.terrain_masks();
    let area = if teleport {
        nearby_mask(unit.sq, terrain.wrap)
    } else {
        adjacent_mask(unit.sq, terrain.wrap)
            & !crate::movement::blocked_border_moves(state, unit, unit.region, terrain)
    } & !bit(unit.sq);
    let region_squares = terrain.locations(unit.region);
    let mut area = if (!teleport && unit.cage().is_some())
        || crate::movement::protected_from_forced_move(state, unit.controller, unit)
    {
        0
    } else {
        area
    };
    let extra_void = if teleport && unit.region != Region::Void { area & terrain.void } else { 0 };
    let mut destinations = StackVec::<Loc, 20>::new();
    // The whole of a larger unit moves one step, and each part stays in its region.
    if !teleport && unit.footprint.is_some() && !geometry::expands(unit) {
        for sq in geometry::squares(if area == 0 { 0 } else { adjacent_mask(unit.sq, terrain.wrap) }) {
            let to = geometry::same_level(unit, sq, terrain);
            if geometry::translation_retains_regions(unit, to, terrain) && geometry::may_force_to(state, unit, to, terrain) {
                destinations.push(to);
            }
        }
        area = 0;
    }
    for (region, squares) in [(unit.region, area & region_squares), (Region::Void, extra_void)] {
        for sq in geometry::squares(squares) {
            let to = Loc { sq, region };
            let legal = if teleport {
                geometry::legal_placement(state, unit, to, terrain)
            } else {
                geometry::may_force_to(state, unit, to, terrain)
            };
            if legal {
                destinations.push(to);
            }
        }
    }
    let mut index = 0;
    std::iter::from_fn(move || {
        let to = destinations.get(index).copied()?;
        index += 1;
        Some(to)
    })
}

fn finish_attack_triggers<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        return;
    }
    let Some(index) = battle.attacker.and_then(|id| state.unit_index(id)) else { return };
    let attacker = state.units[index];
    for (source, trigger) in battle.attack_triggers.drain(..) {
        match trigger {
            AttackTrigger::Plunder(count) => {
                crate::catalog::plunder::discard::<TRACE>(state, source, 1 - battle.attacker_player, count, trace);
            }
            AttackTrigger::UntapAgainstWeaker => state.untap_at(index),
        }
    }
    if !battle.can_continue(state, &attacker) {
        return;
    }
    if let Some(target) = battle.target_unit() {
        use crate::resolution::declared_draw::{self, Completion};
        let mut drawing = false;
        for i in 0..state.immediate_magic.draw_on_attack.len() {
            let effect = state.immediate_magic.draw_on_attack[i];
            if effect.target == target {
                declared_draw::start(state, effect.drawer, effect.source, 1, Completion::Resume);
                drawing = true;
            }
        }
        if drawing {
            state.declared_draw.as_mut().expect("queued attack draws").suspend(
                declared_draw::Continuation::Combat(Box::new(Continuation::AfterAttackDraws(battle))),
            );
            return;
        }
    }
    check_defense::<TRACE, R>(state, battle, attacker, false, registry, trace);
}

/// Recheck both participants after all attack triggers. Never rerun the triggers
/// when the last draw returns, even if the attacker has left the realm.
fn check_defense<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    attacker: Unit,
    undefendable: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    battle.target_stays = battle.original_target_legal(state, Some(&attacker));
    let blocked = undefendable || crate::catalog::site_triggers::first_attack_blocks_defense(state, &attacker);
    let options = if blocked {
        Options::new()
    } else {
        more_defenders(state, Some(&attacker), &battle)
    };
    let available = !blocked && (!options.is_empty() || site::can_defend(state, &battle));
    if TRACE && battle.target_stays && (matches!(battle.target, Some(AttackTarget::Site | AttackTarget::SiteAt(_)))
        || battle.attacked_ally(state).is_some_and(|u| u.is_avatar))
    {
        trace.push(TraceHit {
            card: attacker.card,
            controller: attacker.controller,
            hook_kind: HookKind::DefenseCheck { sq: battle.at.sq, available },
        });
    }
    if available {
        battle.response = Response::Defend { options };
        publish(state, battle);
    } else {
        start_fight::<TRACE, R>(state, battle, registry, trace);
    }
}

pub(crate) fn offer_move_attack(state: &mut GameState, mover: Unit) {
    if mover.controller != state.active_player {
        return;
    }
    let at = Loc { sq: mover.sq, region: mover.region };
    if !mover.is_disabled()
        && attack_targets(state, &mover, at).next().is_some()
    {
        let battle = Battle::new(state, mover, None, Response::ChooseMoveAttack);
        publish(state, battle);
    } else {
        offer_intercept(state, mover.id);
    }
}

pub(crate) fn validate_move_attack(
    state: &GameState,
    player: PlayerId,
    attacker_id: u16,
    target: Option<AttackTarget>,
) -> Result<usize, &'static str> {
    let battle = state.battle.as_ref().ok_or("no battle")?;
    if !matches!(battle.response, Response::ChooseMoveAttack)
        || Some(attacker_id) != battle.attacker
        || battle.player() != player
    {
        return Err("no move and attack choice");
    }
    let index = state.unit_index(attacker_id).ok_or("no mover")?;
    let mover = &state.units[index];
    if battle.multiple.is_some() {
        if target.is_some_and(|t| !battle.additional_targets(state, mover).any(|legal| legal == t)) {
            return Err("illegal additional attack target");
        }
        return Ok(index);
    }
    if !crate::catalog::minion_triggers::permits_attack_choice(state, mover, target) {
        return Err("choose a mandatory attack target");
    }
    let at = Loc { sq: mover.sq, region: mover.region };
    if target.is_some_and(|target| {
        mover.is_disabled()
            || at != battle.at
            || mover.controller != player
            || !target_allowed(state, mover, at, target)
    }) {
        return Err("illegal move and attack target");
    }
    Ok(index)
}

pub(crate) fn offer_intercept(state: &mut GameState, mover_id: u16) {
    if state.phase == Phase::Over || crate::catalog::forced_travel::prevents_interception(state, mover_id) {
        return;
    }
    let Some(index) = state.unit_index(mover_id) else {
        return;
    };
    let mover = state.units[index];
    let options = state.units.iter().filter(|enemy| {
        can_move_or_attack(state, 1 - mover.controller, enemy)
            && state.sees_past_stealth(enemy.id, enemy.controller, &mover)
            && interception_location(state, &mover, enemy).is_some()
            && !state.unit_keywords(enemy).has(Keywords::CANNOT_INTERCEPT)
    }).map(|enemy| enemy.id).collect::<Options>();
    if !options.is_empty() {
        let battle = Battle::new(state, mover, None, Response::Intercept { options });
        publish(state, battle);
    }
}

fn interception_location(state: &GameState, mover: &Unit, enemy: &Unit) -> Option<Loc> {
    geometry::locations(state, mover).find(|&at| {
        geometry::occupies(state, enemy, at)
            && !crate::turn::aura::blocks_combat(state, at)
            && (at.region != Region::Surface
                || !state.unit_keywords(mover).has(Keywords::AIRBORNE)
                || state.unit_keywords(enemy).has(Keywords::AIRBORNE)
                || crate::combat::projectile::ranged_range(state, enemy) > 0)
    })
}

pub(crate) fn response_actions(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    let Some(battle) = &state.battle else { return };
    if player != battle.player() {
        return;
    }
    match battle.response.clone() {
        Response::BeforeDefense { wisp } => {
            if let Some(unit) = battle.attacked_ally(state) {
                let start = out.len();
                out.extend(combat_magic::attack_responses(state, player));
                out.extend(
                    crate::catalog::minion_drags::witherwing_heroes(state, &unit)
                        .map(|hero| Action::ChooseEntity { entity_id: Some(hero) }),
                );
                if out.len() > start { out.push(Action::PassAttackResponses); }
                if wisp {
                    out.extend(evasion_destinations(state, &unit, true).map(|dest| Action::Evade { dest: Some(dest) }));
                    out.push(Action::Evade { dest: None });
                }
            }
        }
        Response::AfterDefense => {
            out.extend(defense_spell_choices(state, battle, player));
            out.push(Action::PassDefenseResponses);
        }
        Response::CastingValor { .. } => {}
        Response::DodgeRoll { .. } => {
            if let Some(unit) = battle.attacked_ally(state) {
                out.extend(evasion_destinations(state, &unit, false).map(|dest| Action::Evade { dest: Some(dest) }));
            }
            out.push(Action::Evade { dest: None });
        }
        Response::ChooseMoveAttack => {
            let Some(index) = battle.attacker.and_then(|id| state.unit_index(id)) else { return };
            let mover = &state.units[index];
            let choice = |target| Action::ChooseMoveAttack { attacker_id: mover.id, target };
            if battle.multiple.is_some() {
                out.extend(battle.additional_targets(state, mover).map(|t| choice(Some(t))));
                out.push(choice(None));
                return;
            }
            if !mover.is_disabled() {
                out.extend(attack_targets(state, mover, battle.at).map(|target| choice(Some(target))));
            }
            out.push(choice(None));
            crate::catalog::minion_triggers::restrict_move_attack(state, mover.id, out);
        }
        Response::Intercept { options } => {
            out.push(Action::Intercept { unit_id: None });
            out.extend(options.into_iter().map(|id| Action::Intercept { unit_id: Some(id) }));
        }
        Response::Defend { options } => {
            if site::can_defend(state, battle) { out.push(Action::DefendWithSite); }
            out.push(Action::Defend { units: Picks::default() });
            // A group too large for one action joins one defender at a time.
            if options.len() > 1 && unordered_defense(state, battle, &options)
                && let Some(units) = Picks::new(&options)
            {
                out.push(Action::Defend { units });
            }
            for &unit_id in &options {
                if carriers_join(state, battle, &[unit_id]) {
                    out.push(Action::Defend { units: Picks::from([unit_id]) });
                    if more_to_decide(state, battle, &options, unit_id) {
                        out.push(Action::ChooseDefender { unit_id });
                    }
                }
            }
        }
        Response::DefendRoute { unit_id } => {
            if let Some(index) = state.unit_index(unit_id) {
                out.extend(defense_routes(state, &state.units[index], battle.at).0
                    .into_iter().map(|path| Action::MoveByPath { unit_id, path, attack: None }));
            }
        }
        Response::Stay | Response::StayBeforeNextDefender => {
            out.push(Action::StayInFight { stay: false });
            out.push(Action::StayInFight { stay: true });
        }
        Response::Britomart { cost, selected: None } => {
            if let Some(attacker) = battle.britomart_at(state)
                && state.available_mana(player) >= u16::from(cost)
            {
                out.extend(crate::catalog::britomart::choices(state, attacker).map(|rescue| {
                    Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: rescue.owner, index: rescue.index }) }
                }));
            }
            out.push(Action::ChooseCemeteryCard { card: None });
        }
        Response::Britomart { cost, selected: Some(rescue) } => {
            if state.available_mana(player) >= u16::from(cost)
                && battle.britomart_at(state).is_some_and(|attacker| {
                    crate::catalog::britomart::choices(state, attacker).any(|choice| choice == rescue)
                })
            {
                out.push(Action::ChoosePayment { pay: true });
            }
            out.push(Action::ChoosePayment { pay: false });
        }
        Response::Allocate { remaining, .. } => {
            if battle.can_assign_site(state) {
                out.push(Action::StrikeDefendingSite);
            }
            let fighters = battle.fighters(state);
            for &target_id in &fighters {
                if !battle.assignments.iter().any(|&(id, _)| id == target_id) {
                    for amount in battle.allocation_amounts(state, &fighters, target_id, remaining) {
                        out.push(Action::AllocateDamage { target_id, amount });
                    }
                }
            }
        }
        Response::AssignLance { artifact_id, .. } => out.extend(battle.lance_choices(artifact_id)),
        Response::Interrogate { payer, life } => {
            if crate::catalog::collection_access::can_pay_interrogator(state, payer, life) {
                out.push(Action::ChoosePayment { pay: true });
            }
            out.push(Action::ChoosePayment { pay: false });
        }
        // The random prompt has the offers.
        Response::AwaitDiscard { .. } => {}
        Response::PreventDamage { chooser } => {
            let pass = battle.strike_pass.as_ref().expect("pending strike damage");
            for choice in prevention_choices(&pass.hits, chooser) {
                out.extend(choice.effects(state).map(|effect| Action::ChooseDamagePrevention {
                    unit_id: choice.unit_id,
                    effect,
                }));
            }
        }
    }
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), ActionError> {
    let battle = state.battle.as_ref().ok_or(ActionError::InvalidChoice("no pending combat"))?;
    if battle.player() != player {
        return Err(ActionError::InvalidChoice("another player must respond to combat"));
    }
    match (battle.response.clone(), action) {
        (Response::Defend { .. }, Action::DefendWithSite) => return site::defend(state).map_err(ActionError::InvalidChoice),
        (Response::Allocate { first_strike, remaining }, Action::StrikeDefendingSite)
            if battle.can_assign_site(state) => {
                let mut battle = take_response(state);
                battle.site_share = remaining;
                resolve_pass::<TRACE, R>(state, battle, first_strike, registry, trace);
            }
        (Response::AssignLance { artifact_id, first_strike }, Action::ChooseDamageModifier { unit_id, .. })
            if battle.lance_choices(artifact_id).any(|choice| choice == action) => {
                let mut battle = take_response(state);
                battle.assign_lance(unit_id);
                resolve_pass::<TRACE, R>(state, battle, first_strike, registry, trace);
            }
        (Response::BeforeDefense { .. }, Action::PassAttackResponses) => {
            let battle = take_response(state);
            finish_attack_triggers::<TRACE, R>(state, battle, registry, trace);
        }
        (Response::BeforeDefense { .. }, Action::ChooseEntity { entity_id: Some(hero) }) => {
            let unit = battle.attacked_ally(state).ok_or(ActionError::InvalidChoice("no attacked ally"))?;
            if !crate::catalog::minion_drags::witherwing_heroes(state, &unit).any(|id| id == hero) {
                return Err(ActionError::InvalidChoice("Witherwing Hero cannot save that minion"));
            }
            let battle = take_response(state);
            crate::effects::bounce_minion(state, unit.id);
            check_state_based_with::<TRACE, R>(state, registry, trace);
            finish_attack_triggers::<TRACE, R>(state, battle, registry, trace);
        }
        (Response::BeforeDefense { wisp }, Action::CastResponse { source, caster_id, target: ResponseTarget::AttackedAlly }) => {
            battle.attacked_ally(state).ok_or(ActionError::InvalidChoice("no attacked ally"))?;
            let cast = combat_magic::plan_response(state, player, source, caster_id, combat_magic::Window::AllyAttacked)?;
            let origin = cast.origin();
            let mut battle = take_response(state);
            let spell = cast.commit::<TRACE>(state, trace);
            crate::catalog::equipment_rules::record_bearer_magic_cast(state, caster_id);
            crate::catalog::equipment_rules::level_artifacts_matching_cost(state, player, spell.card);
            battle.response = Response::DodgeRoll { wisp, spell };
            if let Some(reactions) = crate::casting::reactions::combat_sources(state, origin, None) {
                reactions.dodge_roll::<TRACE, R>(state, battle, registry, trace);
            } else {
                publish_dodge_roll(state, battle);
            }
        }
        (Response::DodgeRoll { wisp, spell }, Action::Evade { dest }) => {
            let unit = if let Some(dest) = dest {
                let unit = battle.attacked_ally(state).ok_or(ActionError::InvalidChoice("no attacked ally"))?;
                if !evasion_destinations(state, &unit, false).any(|candidate| candidate == dest) {
                    return Err(ActionError::InvalidChoice("illegal Dodge Roll destination"));
                }
                Some((unit, dest))
            } else {
                None
            };
            let battle = take_response(state);
            if let Some((unit, dest)) = unit {
                let index = state.unit_index(unit.id).unwrap();
                let from = Loc { sq: unit.sq, region: unit.region };
                let terrain = state.terrain_masks();
                crate::movement::detach_riders_at_border(state, &unit, dest, terrain);
                let walls = crate::movement::CrossingWalls::capture(state, terrain.wrap);
                let to = dest.try_into().expect("offered evasion destination");
                let moves = crate::ecs::relocate::plan_unit_relocation(state, index, to, crate::ecs::relocate::Relocation::Forced)
                    .expect("evasion must preserve world invariants")
                    .commit_with_moves();
                queue_passengers(state, unit.id, moves);
                if TRACE {
                    trace.push(TraceHit { card: unit.card, controller: player, hook_kind: HookKind::ForcedMove { mover: unit.id, to: dest } });
                }
                let crossings = walls.single(state, index);
                let from = (from != battle.at).then_some(from);
                Continuation::DodgeRollAfterFire { battle, wisp, spell, dest, from, crossings }
                    .resume::<TRACE, R>(state, registry, trace);
                return Ok(());
            }
            let owner = battle.suspended_frame();
            Continuation::FinishDodgeRoll { battle, wisp, spell, moved: dest }
                .settle_then_resume::<TRACE, R>(owner, state, registry, trace);
        }
        (Response::BeforeDefense { wisp: true }, Action::Evade { dest }) => {
            if let Some(dest) = dest {
                let id = battle.target_unit().ok_or(ActionError::InvalidChoice("no Wisp"))?;
                let index = state.unit_index(id).ok_or(ActionError::InvalidChoice("no Wisp"))?;
                let unit = state.units[index];
                if !evasion_destinations(state, &unit, true).any(|candidate| candidate == dest) {
                    return Err(ActionError::InvalidChoice("illegal Wisp destination"));
                }
                let battle = take_response(state);
                let moves = crate::catalog::cage::teleport_unit_with_moves(state, index, dest);
                queue_passengers(state, id, moves);
                if TRACE {
                    trace.push(TraceHit { card: unit.card, controller: player, hook_kind: HookKind::Teleport { mover: id, to: dest } });
                }
                let from = battle.at;
                Continuation::evade(state, battle, EvasionReturn::Wisp, from, dest)
                    .resume::<TRACE, R>(state, registry, trace);
            } else {
                let battle = take_response(state);
                offer_attack_responses::<TRACE, R>(state, battle, false, registry, trace);
            }
        }
        (Response::ChooseMoveAttack, Action::ChooseMoveAttack { attacker_id, target })
            if Some(attacker_id) == battle.attacker =>
        {
            let index = validate_move_attack(state, player, attacker_id, target)?;
            let mut battle = take_response(state);
            if let Some(m) = battle.multiple.as_mut() {
                if let Some(AttackTarget::Unit(id)) = target {
                    m.victims.push(id);
                    if battle.additional_targets(state, &state.units[index]).next().is_some() {
                        publish(state, battle);
                        return Ok(());
                    }
                }
                battle.response = Response::Stay;
                declare_attack::<TRACE, R>(state, index, battle, registry, trace);
                return Ok(());
            }
            if let Some(target) = target {
                if TRACE {
                    trace.push(TraceHit { card: state.units[index].card, controller: player, hook_kind: crate::effects::HookKind::MoveAttackResolved });
                }
                battle.at = attack_location(state, &state.units[index], battle.at, target)
                    .expect("validated attack location");
                battle.target = Some(target);
                battle.response = Response::Stay;
                note_attack(state, index);
                declare_attack::<TRACE, R>(state, index, battle, registry, trace);
            } else {
                offer_intercept(state, attacker_id);
            }
        }
        (Response::Intercept { .. }, Action::Intercept { unit_id: None }) => {
            let fight = take_response(state);
            if !fight.defenders.is_empty() {
                start_fight::<TRACE, R>(state, fight, registry, trace);
            }
        }
        (Response::Intercept { mut options }, Action::Intercept { unit_id: Some(id) }) => {
            let index = state.unit_index(id).ok_or(ActionError::InvalidChoice("no such interceptor"))?;
            if !options.contains(&id) {
                return Err(ActionError::InvalidChoice("illegal interception"));
            }
            let mover_id = battle.attacker.ok_or(ActionError::InvalidChoice("no mover"))?;
            let mover = state.units[state.unit_index(mover_id).ok_or(ActionError::InvalidChoice("no mover"))?];
            interception_location(state, &mover, &state.units[index])
                .ok_or(ActionError::InvalidChoice("no shared interception location"))?;
            // Codex, Intercept. The mover makes a single strike against all
            // chosen interceptors. No one attacks or defends in this fight.
            let mut fight = take_response(state);
            state.units[index].tapped = true;
            fight.defenders.push(id);
            options.retain(|option| *option != id);
            if options.is_empty() {
                start_fight::<TRACE, R>(state, fight, registry, trace);
            } else {
                fight.response = Response::Intercept { options };
                publish(state, fight);
            }
        }

        (Response::Defend { options }, Action::ChooseDefender { unit_id }) => {
            if !options.contains(&unit_id)
                || !carriers_join(state, battle, &[unit_id])
                || !more_to_decide(state, battle, &options, unit_id)
            {
                return Err(ActionError::InvalidChoice("illegal defender"));
            }
            let battle = take_response(state);
            Defense::new(state, battle, &[unit_id], true).resume::<TRACE, R>(state, registry, trace);
        }
        (Response::Defend { options }, Action::Defend { units }) => {
            if !units.iter().all(|id| options.contains(id))
                || !carriers_join(state, battle, &units)
                || !unordered_defense(state, battle, &units)
            {
                return Err(ActionError::InvalidChoice("illegal defense group"));
            }
            let battle = take_response(state);
            Defense::new(state, battle, &units, false).resume::<TRACE, R>(state, registry, trace);
        }
        (Response::DefendRoute { unit_id: id }, Action::MoveByPath { unit_id, path, attack: None }) => {
            let index = state.unit_index(id).ok_or(ActionError::InvalidChoice("no such defender"))?;
            let unit = state.units[index];
            let at = battle.at;
            if id != unit_id || (!path.is_empty() && !crate::movement::reachable_path(state, &unit, path)) {
                return Err(ActionError::InvalidChoice("illegal defense route"));
            }
            if crate::movement::route::begin(state, unit, path, Some(at), registry) {
                return Ok(());
            }
            if !defense_route_reaches(state, &unit, path, at) {
                return Err(ActionError::InvalidChoice("illegal defense route"));
            }
            finish_defense_route::<TRACE, R>(state, index, path, &[], registry, trace);
        }
        (Response::AfterDefense, Action::PassDefenseResponses) => {
            let battle = take_response(state);
            finish_defense::<TRACE, R>(state, battle, registry, trace);
        }
        (Response::AfterDefense, Action::CastResponse { source, caster_id, target: ResponseTarget::Defender(defender_id) }) => {
            battle.defender(state, defender_id).ok_or(ActionError::InvalidChoice("choose an ally that defended"))?;
            let cast = combat_magic::plan_response(state, player, source, caster_id, combat_magic::Window::AllyDefends)?;
            let origin = cast.origin();
            let mut battle = take_response(state);
            let spell = cast.commit::<TRACE>(state, trace);
            crate::catalog::equipment_rules::record_bearer_magic_cast(state, caster_id);
            crate::catalog::equipment_rules::level_artifacts_matching_cost(state, player, spell.card);
            battle.response = Response::CastingValor { defender_id, spell };
            if let Some(reactions) = crate::casting::reactions::combat_sources(state, origin, Some(defender_id)) {
                reactions.valor::<TRACE, R>(state, battle, registry, trace);
            } else {
                finish_valor_cast::<TRACE, R>(state, battle, true, registry, trace);
            }
        }
        (
            Response::Britomart { selected: None, .. },
            Action::ChooseCemeteryCard { card: None },
        )
        | (Response::Britomart { selected: Some(_), .. }, Action::ChoosePayment { pay: false }) => {
            let battle = take_response(state);
            strike_undefended_site::<TRACE, R>(state, battle, registry, trace);
        }
        (
            Response::Britomart { cost, selected: None },
            Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) },
        ) => {
            let attacker = battle.britomart_at(state).ok_or(ActionError::InvalidChoice("no rescue at the attacked site"))?;
            let rescue = crate::catalog::britomart::choices(state, attacker)
                .find(|choice| choice.owner == owner && choice.index == index)
                .ok_or(ActionError::InvalidChoice("choose a Mortal in Dame Britomart's cemetery"))?;
            if state.available_mana(player) < u16::from(cost) {
                return Err(ActionError::InsufficientResources("not enough mana for cemetery access"));
            }
            let mut battle = take_response(state);
            if cost == 0 {
                crate::catalog::britomart::rescue::<TRACE, R>(state, attacker, battle.at.sq, rescue, registry, trace);
            } else {
                battle.response = Response::Britomart { cost, selected: Some(rescue) };
                publish(state, battle);
            }
        }
        (
            Response::Britomart { cost, selected: Some(rescue) },
            Action::ChoosePayment { pay: true },
        ) => {
            let attacker = battle.britomart_at(state).ok_or(ActionError::InvalidChoice("no rescue at the attacked site"))?;
            if !crate::catalog::britomart::choices(state, attacker).any(|choice| choice == rescue) {
                return Err(ActionError::InvalidChoice("selected rescue is no longer available"));
            }
            if state.available_mana(player) < u16::from(cost) {
                return Err(ActionError::InsufficientResources("not enough mana for cemetery access"));
            }
            let battle = take_response(state);
            state.record_mana_spent(player, u16::from(cost));
            crate::catalog::britomart::rescue::<TRACE, R>(state, attacker, battle.at.sq, rescue, registry, trace);
        }
        (Response::Stay, Action::StayInFight { stay }) => {
            let mut battle = take_response(state);
            battle.target_stays = stay;
            start_fight::<TRACE, R>(state, battle, registry, trace);
        }
        (Response::StayBeforeNextDefender, Action::StayInFight { stay }) => {
            let mut battle = take_response(state);
            battle.target_stays = stay;
            battle.retention_decided = true;
            continue_defense::<TRACE, R>(state, battle, registry, trace);
        }
        (
            Response::Allocate {
                first_strike,
                remaining,
            },
            Action::AllocateDamage { target_id, amount },
        ) => {
            let fighters = battle.fighters(state);
            if !fighters.contains(&target_id)
                || battle.assignments.iter().any(|&(id, _)| id == target_id)
                || !battle.allocation_amounts(state, &fighters, target_id, remaining).contains(&amount)
            {
                return Err(ActionError::InvalidChoice("illegal combat damage assignment"));
            }
            let mut battle = take_response(state);
            battle.assignments.push((target_id, amount));
            let remaining = remaining - amount;
            if battle.combat_site.is_some() && battle.attacker.is_some() {
                if remaining > 0 && fighters.len() > battle.assignments.len() {
                    battle.response = Response::Allocate { first_strike, remaining };
                    publish(state, battle);
                } else {
                    battle.site_share = remaining;
                    resolve_pass::<TRACE, R>(state, battle, first_strike, registry, trace);
                }
                return Ok(());
            }
            if remaining != 0 {
                if fighters.len() > battle.assignments.len() + 1 {
                    battle.response = Response::Allocate {
                        first_strike,
                        remaining,
                    };
                    publish(state, battle);
                    return Ok(());
                }
                if let Some(&id) = fighters.iter().find(|&&id| {
                    !battle
                        .assignments
                        .iter()
                        .any(|&(assigned, _)| assigned == id)
                }) {
                    battle.assignments.push((id, remaining));
                }
            }
            if battle.attacker.is_none() {
                site::strike::<TRACE, R>(state, battle, registry, trace);
            } else {
                resolve_pass::<TRACE, R>(state, battle, first_strike, registry, trace);
            }
        }
        (Response::PreventDamage { chooser }, Action::ChooseDamagePrevention { unit_id, effect }) => {
            let pass = battle.strike_pass.as_ref().expect("pending strike damage");
            if !prevention_choices(&pass.hits, chooser)
                .any(|choice| choice.unit_id == unit_id && choice.effects(state).any(|option| option == effect))
            {
                return Err(ActionError::InvalidChoice("illegal strike damage prevention"));
            }
            let mut battle = take_response(state);
            let mut pass = battle.strike_pass.take().unwrap();
            choose_prevention(state, &mut pass.hits, unit_id, effect);
            advance_pass::<TRACE, R>(state, battle, *pass, registry, trace);
        }
        (Response::Interrogate { payer, life }, Action::ChoosePayment { pay }) => {
            if pay && !crate::catalog::collection_access::can_pay_interrogator(state, payer, life) {
                return Err(ActionError::InvalidChoice("not enough life to pay Interrogator"));
            }
            let mut battle = take_response(state);
            let pass = battle.strike_pass.take().expect("pending strike pass");
            crate::catalog::collection_access::resolve_interrogation::<TRACE>(state, payer, life, pay, trace);
            interrogate_then_settle::<TRACE, R>(state, battle, *pass, registry, trace);
        }
        _ => return Err(ActionError::InvalidChoice("expected a combat response")),
    }
    Ok(())
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Defense {
    battle: Battle,
    queue: DefenseQueue,
    pub(crate) walking: Option<Walk>,
    arrived: Option<u16>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct DefenseQueue {
    picks: PerUnit<(u16, Option<u16>)>,
    next: usize,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    continue_choosing: bool,
}

/// Called only after the complete route has been checked against the
/// attacked location. The group stays suspended while the route is built.
pub(crate) fn finish_defense_route<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, index: usize, path: MovePath, extra: &[Loc],
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    let mut battle = take_response(state);
    let queue = *battle.defense_queue.take().expect("defense route owns its group");
    let mut defense = Defense { battle, queue, walking: None, arrived: None };
    defense.start_route(state, index, path, extra);
    defense.resume::<TRACE, R>(state, registry, trace);
}

impl Defense {
    pub(crate) fn suspended_frame(&self) -> FrameId {
        self.battle.suspended_frame()
    }

    fn new(state: &GameState, battle: Battle, units: &[u16], continue_choosing: bool) -> Self {
        let picks = units.iter().filter_map(|&id| Some((id, state.live_unit(id)?.carried_by))).collect();
        Self {
            battle,
            queue: DefenseQueue { picks, next: 0, continue_choosing },
            walking: None,
            arrived: None,
        }
    }

    fn start_route(&mut self, state: &mut GameState, index: usize, path: MovePath, extra: &[Loc]) {
        let id = state.units[index].id;
        if path.is_empty() {
            add_arrived_defender(state, &mut self.battle, id);
        } else {
            state.units[index].tapped = true;
            self.walking = Some(Walk::extended(id, path, extra));
        }
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let stationary_group = self.queue.picks.iter().filter(|(_, carrier)| carrier.is_none()).nth(1).is_some();
        while state.phase != Phase::Over {
            if let Some(mut walk) = self.walking.take() {
                walk.defending = true;
                match walk.run::<TRACE, R>(state, registry, trace) {
                    None if crate::movement::pursuit::waiting(state) && state.death_flow.is_none() => {
                        self.walking = Some(walk);
                        crate::movement::pursuit::interrupt(
                            state,
                            crate::movement::shot::Path::Defend(Box::new(self)),
                        );
                        return;
                    }
                    None if walk.awaiting_shot => {
                        let id = walk.id;
                        self.walking = Some(walk);
                        crate::movement::shot::suspend(
                            state,
                            id,
                            crate::movement::shot::Path::Defend(Box::new(self)),
                        );
                        return;
                    }
                    Some(completed) => self.arrived = completed.then_some(walk.id),
                    None => self.walking = Some(walk),
                }
                // Stopping at a new depth can ask a question after the walk's
                // ordinary arrival checks. Resolve it before counting defenders.
                if self.walking.is_some()
                    && (state.death_flow.is_some()
                        || crate::resolution::death::executing_wave(state)
                        || (state.depth_response.is_some() && crate::resolution::death::wait_for_arrival(state)))
                {
                    crate::resolution::death::suspend_combat(
                        state,
                        self.suspended_frame(),
                        Continuation::Defend(Box::new(self)),
                    );
                    return;
                }
                crate::catalog::permanent_actions::surfaced_treasures::<TRACE>(state, trace);
                if let Some(draw) = state.declared_draw.as_mut() {
                    draw.suspend(crate::resolution::declared_draw::Continuation::Defense(Box::new(self)));
                    return;
                }
            }
            if state.phase == Phase::Over {
                return;
            }
            if let Some(id) = self.arrived.take() {
                add_arrived_defender(state, &mut self.battle, id);
            }
            let Some(&(id, carrier)) = self.queue.picks.get(self.queue.next) else {
                break;
            };
            self.queue.next += 1;
            if carrier.is_some() {
                continue;
            }
            let Some(index) = state.unit_index(id) else {
                continue;
            };
            let unit = state.units[index];
            if stationary_group {
                // Only in-place groups may commit more than one independent guard.
                add_arrived_defender(state, &mut self.battle, id);
                continue;
            }
            let (routes, complete) = defense_routes(state, &unit, self.battle.at);
            match routes.as_slice() {
                [] => continue,
                [path] if complete => self.start_route(state, index, *path, &[]),
                _ => {
                    self.battle.defense_queue = Some(Box::new(self.queue));
                    self.battle.response = Response::DefendRoute { unit_id: id };
                    publish(state, self.battle);
                    return;
                }
            }
        }
        // Passengers join after their carriers, including nested rides.
        loop {
            let count = self.battle.defenders.len();
            for &(id, carrier) in &self.queue.picks {
                if carrier.is_some_and(|carrier| self.battle.defenders.contains(&carrier))
                    && !self.battle.defenders.contains(&id)
                {
                    add_arrived_defender(state, &mut self.battle, id);
                }
            }
            if self.battle.defenders.len() == count {
                break;
            }
        }
        if self.queue.continue_choosing && state.phase != Phase::Over {
            if !self.battle.retention_decided && self.battle.target_stays
                && self.battle.attacked_ally(state).is_some()
                && !self.battle.arrived(state).is_empty()
            {
                self.battle.response = Response::StayBeforeNextDefender;
                publish(state, self.battle);
            } else {
                continue_defense::<TRACE, R>(state, self.battle, registry, trace);
            }
        } else {
            offer_defense_responses::<TRACE, R>(state, self.battle, registry, trace);
        }
    }
}

/// Codex, Attack 3.a–b. Resolve each defender and its interruptions before
/// recomputing the next choices. A trigger can remove or enable further guards.
fn continue_defense<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let attacker = battle.attacker.and_then(|id| state.unit_index(id)).map(|slot| &state.units[slot]);
    if battle.attacker.is_some() && attacker.is_none_or(|unit| !battle.can_continue(state, unit)) {
        return;
    }
    let options = more_defenders(state, attacker, &battle);
    if !options.is_empty() || site::can_defend(state, &battle) {
        battle.response = Response::Defend { options };
        publish(state, battle);
    } else {
        offer_defense_responses::<TRACE, R>(state, battle, registry, trace);
    }
}

fn defense_spell_choices<'a>(
    state: &'a GameState,
    battle: &'a Battle,
    player: PlayerId,
) -> impl Iterator<Item = Action> + 'a {
    combat_magic::response_choices(state, player, combat_magic::Window::AllyDefends).flat_map(move |(source, caster_id)| {
        battle.defenders.iter().copied().filter_map(move |defender_id| {
            battle.defender(state, defender_id)?;
            Some(Action::CastResponse { source, caster_id, target: ResponseTarget::Defender(defender_id) })
        })
    })
}

fn offer_defense_responses<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over || battle.attacker.is_some_and(|id| state.unit_index(id).is_none()) {
        return;
    }
    if !battle.defenders.is_empty()
        && defense_spell_choices(state, &battle, 1 - battle.attacker_player).next().is_some()
    {
        battle.response = Response::AfterDefense;
        publish(state, battle);
    } else {
        finish_defense::<TRACE, R>(state, battle, registry, trace);
    }
}

fn finish_defense<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut defenders = SmallVec::new();
    for &id in &battle.defenders {
        if battle.defender(state, id).is_some() {
            defenders.push(id);
        }
    }
    battle.defenders = defenders;
    if !battle.retention_decided && (!battle.defenders.is_empty() || (battle.combat_site.is_some() && battle.attacker.is_some())) && battle.target_stays
        && battle.attacked_ally(state).is_some()
    {
        battle.response = Response::Stay;
        publish(state, battle);
    } else {
        start_fight::<TRACE, R>(state, battle, registry, trace);
    }
}

fn add_arrived_defender(state: &mut GameState, battle: &mut Battle, id: u16) {
    if let Some(index) = state.unit_index(id) {
        let unit = state.units[index];
        // The cost was paid before moving. Disability on arrival prevents
        // striking back, but an arrived defender still takes the hit (§76).
        if unit.controller == 1 - battle.attacker_player && geometry::occupies(state, &unit, battle.at) {
            let unit = &mut state.units[index];
            unit.tapped = true;
            battle.retention_decided = false;
            battle.defenders.push(id);
        }
    }
}

pub(crate) fn fight_moved_unit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    attacker: Unit,
    target: u16,
    at: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut battle = Battle::new(state, attacker, Some(AttackTarget::Unit(target)), Response::Stay);
    battle.at = at;
    start_fight::<TRACE, R>(state, battle, registry, trace);
}

/// A fight started by a spell. The struck unit's location is where the strike occurs.
pub(crate) fn spell_fight<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    attacker: Unit,
    target: u16,
    at: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut battle = Battle::new(state, attacker, Some(AttackTarget::Unit(target)), Response::Stay);
    battle.at = at;
    battle.then_spell = true;
    start_fight::<TRACE, R>(state, battle, registry, trace);
}

fn start_fight<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        return;
    }
    let legal = if battle.declared_attack || battle.attacker.is_none() {
        let attacker = battle.attacker.and_then(|id| state.unit_index(id)).map(|slot| &state.units[slot]);
        if battle.attacker.is_some() && attacker.is_none_or(|unit| !battle.can_continue(state, unit)) {
            return;
        }
        battle.original_target_legal(state, attacker)
    } else {
        true
    };
    battle.target_stays &= legal;
    // Lord of Fear FAQ. A lone guard still taps and arrives. Only when the
    // window closes, after the attacked unit's choice, can defense be negated.
    if !battle.interception && !battle.defenders.is_empty()
        && crate::catalog::minion_combat::enemies_cannot_defend_alone(state, 1 - battle.attacker_player)
        && battle.fighters(state).len() < 2
    {
        battle.defenders.clear();
        battle.target_stays = legal;
    }
    if let Some(mut m) = battle.multiple.take() {
        for &id in &battle.fighters(state) {
            if !m.fighters.contains(&id) {
                m.fighters.push(id);
            }
        }
        m.current += 1;
        if let Some(&id) = m.victims.get(m.current) {
            let Some(index) = battle.attacker.and_then(|id| state.unit_index(id)) else { return };
            battle.multiple = Some(m);
            battle.target = Some(AttackTarget::Unit(id));
            battle.follow_target(state);
            battle.target_stays = true;
            battle.retention_decided = false;
            battle.defenders.clear();
            battle.response = Response::Stay;
            declare_attack::<TRACE, R>(state, index, battle, registry, trace);
            return;
        }
        battle.target_stays = false;
        battle.defenders.clear();
        for id in m.fighters {
            battle.defenders.push(id);
        }
    }
    if battle.combat_site.is_some() {
        site::begin::<TRACE,R>(state, battle, registry, trace);
    } else if matches!(battle.target, Some(AttackTarget::Site | AttackTarget::SiteAt(_))) && battle.defenders.is_empty() {
        if battle.target_stays && let Some(attacker) = battle.britomart_at(state) {
            let cost = crate::collection::access_cost(state);
            if state.available_mana(attacker.controller) >= u16::from(cost)
                && crate::catalog::britomart::choices(state, attacker).next().is_some()
            {
                let mut battle = battle;
                battle.response = Response::Britomart { cost, selected: None };
                publish(state, battle);
                return;
            }
        }
        strike_undefended_site::<TRACE, R>(state, battle, registry, trace);
    } else {
        start_pass::<TRACE, R>(state, battle, true, registry, trace);
    }
}

fn strike_undefended_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    battle: Battle,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if battle.target_stays && let Some(index) = battle.attacker.and_then(|id| state.unit_index(id)) {
        let attacker = &state.units[index];
        let source = crate::effects::EffectCtx::from_unit(attacker);
        let raw = state.unit_attack(attacker).saturating_add(
            crate::catalog::minion_combat::boudicca_site_attack_bonus(state, attacker),
        );
        let power = crate::catalog::equipment_rules::site_strike_damage(state, attacker, raw);
        let victim = state.sites.get(usize::from(battle.at.sq)).and_then(|site| site.map(|site| site.controller));
        let life = |state: &GameState| victim.and_then(|player| state.avatar_of(player)).map(|avatar| avatar.life);
        let before = life(state);
        let ward = TRACE.then(|| state.sites[battle.at.sq as usize]).flatten().filter(|site| site.ward);
        crate::effects::damage_site_from(state, battle.at.sq, power, &source, crate::effects::SiteDamage::Attack);
        if let Some(site) = ward && power > 0
            && state.sites[battle.at.sq as usize].is_some_and(|s| !s.ward)
        {
            trace.push(TraceHit {
                card: site.card,
                controller: site.controller,
                hook_kind: HookKind::SiteWardBlocked { amount: power },
            });
        }
        crate::catalog::borrowed_abilities::on_site_struck(state, state.units[index].id, battle.at.sq);
        if let (Some(player), Some(before), Some(after)) = (victim, before, life(state)) {
            crate::catalog::minion_drags::undefended_life_lost(state, player, battle.at.sq, battle.attacker_player, before - after);
        }
        state.units[index].interact();
        crate::catalog::minion_flights::after_site_strike::<TRACE>(state, state.units[index].id, battle.at.sq, trace);
        if crate::combat::site_attack::resolve::<TRACE>(state, battle.at.sq, trace) {
            crate::resolution::death::wait_for_arrival(state);
            return;
        }
    }
    check_state_based_with::<TRACE, R>(state, registry, trace);
}

fn start_pass<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    first_strike: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        return;
    }
    let Some(index) = battle.attacker.and_then(|id| state.unit_index(id)) else {
        finish_fight::<TRACE, R>(state, &battle, registry, trace);
        return;
    };
    let attacker = state.units[index];
    let fighters = battle.fighters(state);
    if site::participant(state, &battle).is_none() {
        battle.combat_site = None;
    }
    let struck = fighters.len() + usize::from(battle.combat_site.is_some());
    if struck == 0 {
        finish_fight::<TRACE, R>(state, &battle, registry, trace);
        return;
    }
    if first_strike {
        for id in std::iter::once(attacker.id).chain(fighters.iter().copied()) {
            crate::catalog::minion_restrictions::on_fight(state, id);
        }
    }
    let lance_bonus = attacker_lances(state, &attacker, &fighters);
    if strikes_in_pass(state, &battle, &attacker, first_strike, lance_bonus) {
        // Declare a split of the whole pool. Before resolving its shares,
        // separate each Lance back out so it remains an orderable modifier.
        let power = state.unit_attack(&attacker).saturating_add(if struck > 1 { lance_bonus } else { 0 });
        if power > 0 && struck > 1 {
            battle.response = Response::Allocate {
                first_strike,
                remaining: power,
            };
            publish(state, battle);
            return;
        }
        if power > 0 {
            match fighters.first() {
                Some(&id) => battle.assignments.push((id, power)),
                None => battle.site_share = power,
            }
        }
    }
    resolve_pass::<TRACE, R>(state, battle, first_strike, registry, trace);
}

fn finish_pass<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    first_strike: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if first_strike {
        battle.assignments.clear();
        battle.lance_targets.clear();
        let owner = battle.suspended_frame();
        Continuation::NormalStrike(battle).settle_then_resume::<TRACE, R>(owner, state, registry, trace);
    } else {
        finish_fight::<TRACE, R>(state, &battle, registry, trace);
    }
}

fn finish_fight<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    battle: &Battle,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if battle.then_spell {
        if state.death_flow.is_some() {
            crate::resolution::death::suspend_combat(state, battle.suspended_frame(), Continuation::FinishSpellFight);
        } else {
            crate::catalog::special_actions::fight_done::<TRACE, R>(state, registry, trace);
        }
    }
}

/// A Lance only helps strikes against units, so it waits while a site fights alone.
fn attacker_lances(state: &GameState, attacker: &Unit, fighters: &[u16]) -> i16 {
    if fighters.is_empty() { 0 } else { crate::catalog::lance::bonus(state, attacker.id) }
}

fn strikes_in_pass(
    state: &GameState, battle: &Battle, unit: &Unit, first_strike: bool, lance_bonus: i16,
) -> bool {
    !unit.is_disabled() && if first_strike {
        lance_bonus > 0
            || state.unit_keywords(unit).has(Keywords::STRIKE_FIRST)
            || (!unit.silenced && unit.twin_of.is_some_and(|original| {
                let original = original.get();
                if Some(unit.id) == battle.attacker {
                    battle.fighters(state).contains(&original)
                } else {
                    battle.attacker == Some(original)
                }
            }))
            || (battle.declared_attack && Some(unit.id) == battle.attacker
                && crate::catalog::minion_combat::strikes_first_while_attacking(state, unit))
    } else {
        !battle.first_strikers.contains(&unit.id)
    }
}

/// A strike still happened if damage was prevented or redirected. Only
/// positive contributions to a settled hit are eligible for damage credit.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct StrikeOutcome {
    source: u16,
    target: u16,
    credit_to: Option<u16>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct StrikePass {
    first_strike: bool,
    /// Damage struck to a site that is taking part in the fight.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    site_damage: Vec<(crate::effects::EffectCtx, i16)>,
    hits: PerUnit<Option<Impact>>,
    outcomes: PerUnit<StrikeOutcome>,
    spent_lances: PerUnit<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "smallvec::SmallVec::is_empty"))]
    stealthed_strikers: smallvec::SmallVec<[u16; 2]>,
    rack_triggers: Vec<crate::catalog::rack::Stretch>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "smallvec::SmallVec::is_empty"))]
    healing: smallvec::SmallVec<[StrikeHealing; 4]>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    splash: Vec<crate::damage::splash::Splash>,
    /// Interrogator's draws and Men of Leng's discards for strikes on Avatars.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "smallvec::SmallVec::is_empty"))]
    interrogations: smallvec::SmallVec<[crate::catalog::area_effects::Owed; 2]>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    credit: Option<crate::catalog::warp::StrikeCredit>,
}

impl StrikePass {
    fn new(first_strike: bool) -> Self {
        Self {
            first_strike,
            site_damage: Vec::new(),
            hits: PerUnit::new(),
            outcomes: PerUnit::new(),
            spent_lances: PerUnit::new(),
            stealthed_strikers: smallvec::SmallVec::new(),
            rack_triggers: Vec::new(),
            healing: smallvec::SmallVec::new(),
            splash: Vec::new(),
            interrogations: smallvec::SmallVec::new(),
            credit: None,
        }
    }

    /// A strike can produce no hit at all. Remember its source separately
    /// from the recipients until prevention and concurrent healing finish.
    fn record_striker(&mut self, unit: &mut Unit) {
        unit.turn_actions |= Unit::INTERACTED;
        if unit.stealth {
            self.stealthed_strikers.push(unit.id);
        }
    }
}

#[cfg(feature = "serde")]
fn is_zero(amount: &i16) -> bool {
    *amount == 0
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct StrikeHealing {
    recipient: u16,
    player: PlayerId,
    amount: i16,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct IncomingStrike {
    recipient: u16,
    /// The striking unit. A site strikes without being one.
    source_id: Option<u16>,
    source_card: CardId,
    modifiers: crate::damage::modify::Strike,
    /// The Lances assigned to this share of a split strike. Any other strike uses them all.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    lances: Option<SmallVec<[u16; 2]>>,
    amount: i16,
    lethal: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    healing_player: Option<PlayerId>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "crate::engine::no_healing"))]
    next_strike_healing: [u8; 2],
}

impl IncomingStrike {
    fn origin(&self) -> crate::damage::modify::Origin<'_> {
        crate::damage::modify::Origin {
            unit: self.source_id, strike: Some(self.modifiers), lances: self.lances.as_deref(),
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct PendingDamage {
    battle: Battle,
    pass: StrikePass,
    strikes: PerUnit<IncomingStrike>,
    retaliation_count: usize,
}

impl PendingDamage {
    pub(crate) fn origin(&self, strike: usize) -> crate::damage::modify::Origin<'_> {
        self.strikes[strike].origin()
    }

    pub(crate) fn after_redirect<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, hits: &[crate::damage::redirect::Hit],
        registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        self.finish::<TRACE, R>(state, Some(hits), registry, trace);
    }

    fn finish<const TRACE: bool, R: ScriptRegistry>(
        mut self, state: &mut GameState, redirected: Option<&[crate::damage::redirect::Hit]>,
        registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        let mut totals: PerUnit<crate::damage::prevention::DamageAmount> =
            smallvec::smallvec![Default::default(); state.units.len()];
        let mut recipients = PerUnit::<usize>::new();
        let mut group = crate::damage::prevention::DamageGroup::default();
        let mut retaliations = self.retaliation_count;
        for (index, strike) in self.strikes.iter_mut().enumerate() {
            let mut hit = redirected.map_or_else(
                || crate::damage::redirect::Hit::direct(strike.recipient, strike.amount),
                |hits| hits[index],
            );
            hit.settle(state, strike.origin());
            // Splash repeats the full damage of the modified strike.
            strike.amount = hit.amount;
            // It can leave the realm while a player answers a redirect.
            let Some(slot) = state.unit_index(hit.recipient) else {
                retaliations -= usize::from(index < self.retaliation_count);
                continue;
            };
            let mut amount = crate::damage::prevention::prepare_strike_in_group(
                state, slot, strike.source_card, hit.amount,
                strike.source_id.map(|id| crate::damage::prevention::UnitSource::new(id, false)), &mut group,
            );
            if let Some(source) = strike.source_id {
                self.pass.outcomes.push(StrikeOutcome {
                    source,
                    target: strike.recipient,
                    credit_to: (amount.reduced > 0).then_some(hit.recipient),
                });
            }
            if amount.reduced > 0 {
                for player in strike_modifiers::healed_players(strike.healing_player, strike.next_strike_healing) {
                    self.pass.healing.push(StrikeHealing {
                        recipient: hit.recipient, player, amount: amount.reduced,
                    });
                }
                amount.lethal = strike.lethal;
                amount.draw_on_death = hit.draw_on_death;
            }
            recipients.push(slot);
            totals[slot].add(amount);
        }
        self.pass.hits.extend(group.finish_with_choices(state).into_iter().map(Some));
        // Retain attack-before-retaliation offer order even though the
        // contributions were collected beginning with retaliation.
        let (retaliation, attack) = recipients.split_at(retaliations);
        for &slot in attack.iter().chain(retaliation) {
            let amount = std::mem::take(&mut totals[slot]);
            if let Some(hit) = Impact::strike(state, state.units[slot].id, amount) {
                self.pass.hits.push(Some(hit));
            }
        }
        for strike in &self.strikes {
            let Some(source_id) = strike.source_id else { continue };
            crate::catalog::identity_control::note_strike(state, source_id, strike.recipient);
            if let Some(drawer) =
                crate::catalog::collection_access::interrogator_drawer(state, source_id, strike.recipient)
            {
                self.pass.interrogations.push(crate::catalog::area_effects::Owed::Interrogation(drawer.0, drawer.1));
            }
        }
        for strike in &self.strikes {
            let Some(source) = strike.source_id else { continue };
            self.pass.splash.extend(crate::catalog::artifacts_avatars::splashes(
                state, source, strike.recipient, strike.amount,
            ));
        }
        advance_pass::<TRACE, R>(state, self.battle, self.pass, registry, trace);
    }

    /// Order replacements if there are any, then deal the damage.
    fn start<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        if self.strikes.iter().any(|strike| strike.modifiers.has_modifiers())
            || crate::damage::redirect::has_replacements(state)
        {
            use crate::damage::redirect::{After, Redirect};
            let incoming = self.strikes.clone();
            Redirect::start::<TRACE, R>(
                state,
                incoming.iter().map(|strike| (strike.recipient, strike.amount)),
                After::Combat(Box::new(self)), registry, trace,
            );
        } else {
            self.finish::<TRACE, R>(state, None, registry, trace);
        }
    }
}

fn resolve_pass<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    first_strike: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(index) = battle.attacker.and_then(|id| state.unit_index(id)) else {
        finish_pass::<TRACE, R>(state, battle, first_strike, registry, trace);
        return;
    };
    let attacker = state.units[index];
    let fighters = battle.fighters(state);
    let attacker_lances = attacker_lances(state, &attacker, &fighters);
    let attacker_strikes = strikes_in_pass(state, &battle, &attacker, first_strike, attacker_lances);
    let split = fighters.len() + usize::from(battle.combat_site.is_some()) > 1;
    if attacker_strikes && split && attacker_lances > 0
        && battle.choose_lance_share(state, &attacker, first_strike)
    {
        publish(state, battle);
        return;
    }
    let mut strikes = PerUnit::new();
    let mut pass = StrikePass::new(first_strike);
    let site_share = std::mem::take(&mut battle.site_share);
    // A doubling applies to every allied strike in this pass, then it is spent.
    let mut struck = [false; 2];
    for &id in &fighters {
        let defender = state.unit_index(id).unwrap();
        let unit = state.units[defender];
        let keywords = state.unit_keywords(&unit);
        let lance_bonus = crate::catalog::lance::bonus(state, unit.id);
        if (!battle.declared_attack || !crate::catalog::minion_combat::doesnt_strike_back_while_defending(state, &unit))
            && strikes_in_pass(state, &battle, &unit, first_strike, lance_bonus)
        {
            if first_strike {
                battle.first_strikers.push(id);
            }
            struck[usize::from(unit.controller)] = true;
            let next_strike_healing = state
                .immediate_magic
                .as_mut()
                .map_or([0; 2], |m| m.take_strike_healing(id));
            if !battle.declared_attack || !crate::catalog::minion_combat::takes_no_damage_while_attacking(state, &attacker) {
                let raw_power = state.unit_attack(&unit)
                    .saturating_add(crate::combat::strike_modifiers::bonus_against_unit(state, &unit, &attacker));
                let power = if attacker.protected_from_card(state, unit.card) { 0 } else { raw_power };
                strikes.push(IncomingStrike {
                    recipient: attacker.id,
                    source_id: Some(unit.id),
                    source_card: unit.card,
                    modifiers: crate::damage::modify::Strike::unit(state, unit.controller, lance_bonus > 0),
                    lances: None,
                    amount: power,
                    lethal: keywords.has(Keywords::LETHAL)
                        || crate::catalog::minion_combat::is_lethal_against(state, &unit, &attacker),
                    healing_player: crate::combat::strike_modifiers::healing_player(state, &unit),
                    next_strike_healing,
                });
            }
            crate::catalog::rack::capture(state, id, attacker.id, &mut pass.rack_triggers);
            pass.record_striker(&mut state.units[defender]);
            if lance_bonus > 0 {
                pass.spent_lances.push(id);
            }
        }
    }
    if !first_strike && let Some(site) = site::participant(state, &battle)
        && !crate::catalog::minion_combat::takes_no_damage_while_attacking(state, &attacker)
    {
        strikes.push(site::blow(state, &site, &attacker, site::power(&site)));
    }
    let retaliation_count = strikes.len();
    if attacker_strikes && first_strike {
        battle.first_strikers.push(attacker.id);
    }
    if attacker_strikes {
        // The site takes its share of the attacker's own power. A Lance adds nothing to it.
        if site_share > 0 {
            let damage = crate::catalog::equipment_rules::site_strike_damage(state, &attacker, site_share);
            pass.site_damage.push((crate::effects::EffectCtx::from_unit(&attacker), damage));
        }
        struck[usize::from(attacker.controller)] |= !fighters.is_empty();
        let base_lethal = state.unit_keywords(&attacker).has(Keywords::LETHAL);
        let healing_player = crate::combat::strike_modifiers::healing_player(state, &attacker);
        let next_strike_healing = if fighters.is_empty() {
            [0; 2]
        } else {
            state
                .immediate_magic
                .as_mut()
                .map_or([0; 2], |m| m.take_strike_healing(attacker.id))
        };
        for &id in &fighters {
            let target = state.unit_index(id).expect("fighter in the realm");
            let lethal = base_lethal
                || crate::catalog::minion_combat::is_lethal_against(state, &attacker, &state.units[target]);
            let amount = battle.assignments.iter()
                .find_map(|&(target_id, damage)| (target_id == id).then_some(damage))
                .unwrap_or(0);
            let raw_damage = amount.saturating_add(
                crate::combat::strike_modifiers::bonus_against_unit(state, &attacker, &state.units[target]),
            );
            let damage = if state.units[target].protected_from_card(state, attacker.card) {
                0
            } else {
                raw_damage
            };
            let share = split.then(|| battle.lances_assigned(state, attacker.id, id));
            let any_lance = share.as_ref().map_or(attacker_lances > 0, |lances| !lances.is_empty());
            strikes.push(IncomingStrike {
                recipient: id,
                source_id: Some(attacker.id),
                source_card: attacker.card,
                modifiers: crate::damage::modify::Strike::unit(state, attacker.controller, any_lance),
                lances: share,
                amount: damage,
                lethal,
                healing_player,
                next_strike_healing,
            });
            crate::catalog::rack::capture(state, attacker.id, id, &mut pass.rack_triggers);
        }
        if attacker_lances > 0 {
            pass.spent_lances.push(attacker.id);
        }
        pass.record_striker(&mut state.units[index]);
    }
    for player in [0, 1] {
        if struck[usize::from(player)] {
            state.immediate_magic.spend_strike_doublings(player);
        }
    }
    PendingDamage { battle, pass, strikes, retaliation_count }.start::<TRACE, R>(state, registry, trace);
}

fn advance_pass<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    mut pass: StrikePass,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if let Some(chooser) = advance_prevention(state, &mut pass.hits) {
        battle.response = Response::PreventDamage { chooser };
        battle.strike_pass = Some(Box::new(pass));
        publish(state, battle);
        return;
    }

    let site_strikers: smallvec::SmallVec<[u16; 4]> = pass.site_damage.iter().filter_map(|(source, _)| source.source_unit).collect();
    for (source, amount) in pass.site_damage.drain(..) {
        let kind = if battle.declared_attack && source.source_unit == battle.attacker {
            crate::effects::SiteDamage::Attack
        } else {
            crate::effects::SiteDamage::Strike
        };
        crate::effects::damage_site_from(state, battle.at.sq, amount, &source, kind);
    }
    let attacker = battle.attacker;
    let mut death_blows = 0;
    let mut credit = attacker
        .filter(|&id| battle.declared_attack
            && (state.warps.iter().any(|effect| effect.unit_id == id)
                || state.unit_index(id).is_some_and(|i| {
                    crate::catalog::artifacts_avatars::tracks_attack_kill(state, &state.units[i])
                        || crate::catalog::minion_entry::tracks_attack_kill(state, &state.units[i])
                })))
        .map(|attacker| crate::catalog::warp::StrikeCredit { attacker, ..Default::default() });
    for hit in pass.hits.iter().flatten().filter(|hit| hit.amount > 0) {
        let Some(target) = state.unit_index(hit.unit_id) else { continue };
        let excess = if battle.spills_excess(state).is_some() {
            hit.amount.saturating_sub(split::damage_to_kill(state, &state.units[target], hit.lethal))
        } else {
            0
        };
        // An effect can make two minions of one player fight each other.
        let striker = pass.outcomes.iter().find(|outcome| outcome.credit_to == Some(hit.unit_id));
        let dealer = striker.and_then(|outcome| state.unit_index(outcome.source)).map_or_else(
            || if Some(hit.unit_id) == attacker { 1 - battle.attacker_player } else { battle.attacker_player },
            |index| state.units[index].controller,
        );
        death_blows |= crate::effects::apply_damage_by(state, target, hit.amount, hit.times, hit.lethal, dealer);
        if hit.draw_on_death {
            state.kill_credit.record_redirect_death_draw(hit.unit_id);
        }
        for outcome in &pass.outcomes {
            let source = outcome.source;
            let recipient = hit.unit_id;
            if outcome.credit_to != Some(recipient) {
                continue;
            }
            state.kill_credit.record(crate::ecs::credit::Cause::Damage, Some(source), Some(recipient));
            if Some(source) == attacker && excess > 0 {
                crate::catalog::minion_restrictions::on_attack_excess(state, source, excess);
            }
            if Some(source) == attacker
                && let Some(credit) = &mut credit
                && !credit.damaged.contains(&recipient)
            {
                credit.damaged.push(recipient);
            }
        }

    }
    for heal in std::mem::take(&mut pass.healing) {
        if pass.hits.iter().flatten().any(|hit| hit.unit_id == heal.recipient && hit.amount > 0) {
            crate::effects::gain_avatar_life(state, heal.player, heal.amount);
        }
    }
    for &id in &pass.spent_lances {
        crate::catalog::lance::break_after_strike(state, id);
    }
    for strike in &pass.outcomes {
        strike_modifiers::finish(state, strike.source, strike.target);
    }
    pass.interrogations.insert_many(0, crate::catalog::area_effects::take_discards(state));
    for &id in &pass.stealthed_strikers {
        if let Some(index) = state.unit_index(id) {
            state.units[index].interact();
        }
    }
    for &striker in &site_strikers {
        crate::catalog::minion_flights::after_site_strike::<TRACE>(state, striker, battle.at.sq, trace);
    }
    crate::effects::finish_death_blows(state, death_blows);
    pass.credit = credit;
    if pass.splash.is_empty() {
        interrogate_then_settle::<TRACE, R>(state, battle, pass, registry, trace);
        return;
    }
    let hits = std::mem::take(&mut pass.splash);
    battle.strike_pass = Some(Box::new(pass));
    let after = crate::catalog::area_effects::AfterStrike::Fight(Box::new(battle));
    crate::damage::splash::resolve::<TRACE, R>(state, hits, after, registry, trace);
}

impl Battle {
    /// Only damage that actually landed counts for attack kills. The
    /// recipient can change while a player is redirecting a sword's damage.
    pub(crate) fn credit_splash(&mut self, source: u16, recipient: u16) {
        if let Some(credit) = self.strike_pass.as_mut().and_then(|pass| pass.credit.as_mut())
            && credit.attacker == source && !credit.damaged.contains(&recipient)
        {
            credit.damaged.push(recipient);
        }
    }

    pub(crate) fn after_splash<const TRACE: bool, R: ScriptRegistry>(
        mut self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        let pass = self.strike_pass.take().expect("splash follows a strike pass");
        interrogate_then_settle::<TRACE, R>(state, self, *pass, registry, trace);
    }
}

/// Returns whether a fight was waiting for Men of Leng's discard.
pub(crate) fn after_discard<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
) -> bool {
    if !state.battle.as_ref().is_some_and(|battle| matches!(battle.response, Response::AwaitDiscard { .. })) {
        return false;
    }
    let mut battle = take_response(state);
    let pass = battle.strike_pass.take().expect("pending strike pass");
    interrogate_then_settle::<TRACE, R>(state, battle, *pass, registry, trace);
    true
}

/// These choices follow the strike and precede the death scan.
fn interrogate_then_settle<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    mut pass: StrikePass,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    while state.phase != Phase::Over && !pass.interrogations.is_empty() {
        use crate::catalog::area_effects::Owed;
        let (drawer, life) = match pass.interrogations.remove(0) {
            Owed::Interrogation(drawer, life) => (drawer, life),
            Owed::Discard { ctx, victim } => {
                if crate::catalog::area_effects::discard::<TRACE>(state, ctx, victim, trace) {
                    battle.response = Response::AwaitDiscard { victim };
                    battle.strike_pass = Some(Box::new(pass));
                    publish(state, battle);
                    return;
                }
                continue;
            }
        };
        let payer = 1 - drawer;
        if crate::catalog::collection_access::can_pay_interrogator(state, payer, life) {
            battle.response = Response::Interrogate { payer, life };
            battle.strike_pass = Some(Box::new(pass));
            publish(state, battle);
            return;
        }
        crate::catalog::collection_access::resolve_interrogation::<TRACE>(state, payer, life, false, trace);
    }
    let credit = pass.credit.take();
    crate::engine::settle_with_credit::<TRACE, R>(state, registry, trace, credit.as_ref());
    if pass.rack_triggers.is_empty() {
        finish_pass::<TRACE, R>(state, battle, pass.first_strike, registry, trace);
    } else {
        crate::catalog::rack::start::<TRACE, R>(
            state,
            pass.rack_triggers,
            crate::catalog::rack::AfterStrike::Fight(Box::new(Continuation::FinishStrikePass {
                battle,
                first_strike: pass.first_strike,
            })),
            registry,
            trace,
        );
    }
}

#[cfg(all(test, feature = "serde"))]
#[test]
fn attack_trigger_replay_keeps_printed_labels() {
    for (trigger, label) in [
        (AttackTrigger::Plunder(3), "Baldassare"),
        (AttackTrigger::UntapAgainstWeaker, "SirKay"),
    ] {
        assert_eq!(serde_json::to_value(trigger).unwrap(), serde_json::json!({"variant": label}));
    }
}
