pub(crate) mod magic;
pub(crate) mod projectile;
pub(crate) mod site;
pub(crate) mod site_attack;
pub(crate) mod strike_modifiers;

use crate::cards::{CardId, Keywords};
use crate::ecs::frame::{DecisionId, FrameId};
use crate::ecs::geometry;
use crate::effects::damage_site;
use crate::generated_rule_permissions::BattleRule;
use crate::grid::{Loc, Region, NUM_SQUARES, adjacent_mask, bit, nearby_mask};
use crate::combat::magic::{self as combat_magic, PaidResponse};
use crate::state::{GameState, PlayerId, Unit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub enum AttackTarget {
    Unit(u16),
    UnitAt { unit_id: u16, at: Loc },
    /// Attack the site at the attacker's anchor.
    Site,
    SiteAt(u8),
}

pub(crate) fn can_move_or_attack(state: &GameState, player: PlayerId, unit: &Unit) -> bool {
    unit.controller == player
        && !unit.tapped
        && !unit.is_disabled()
        && (unit.is_avatar
            || unit.entered_turn != state.turn
            || state.unit_keywords(unit).has(Keywords::CHARGE))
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
        || (!attacker.silenced && attacker.card.battle_rule()==Some(BattleRule::ForbidAttackAndDefense))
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
    (at.region == Region::Surface
        || (matches!(at.region, Region::Underground | Region::Underwater)
            && crate::catalog::minion_restrictions::subsurface_site_attackable(state, at.sq)))
        && (attacker.silenced
            || !attacker
                .card
                .def()
                .keywords
                .has(Keywords::CANNOT_ATTACK_SITES))
        && state
            .sites
            .get(at.sq as usize)
            .and_then(Option::as_ref)
            .is_some_and(|site| {
                !site.is_rubble
                    && site.controller != attacker.controller
                    && !crate::catalog::identity_control::truce_blocks(state, attacker.controller, site.controller)
            })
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
            let surface = Loc { sq, region: Region::Surface };
            if geometry::occupies(state, &placed, surface) && site_target_allowed(state, attacker, surface) {
                Some(surface)
            } else if matches!(placed.region, Region::Underground | Region::Underwater) {
                let sub = Loc { sq, region: placed.region };
                (geometry::occupies(state, &placed, sub) && site_target_allowed(state, attacker, sub))
                    .then_some(sub)
            } else {
                None
            }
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
use crate::engine::{Action, PromptReply, check_state_based_with, ResponseTarget, CemeteryCard};
use crate::movement::{Walk, shortest_path};
use crate::stackvec::StackVec;
use smallvec::SmallVec;
use crate::state::Phase;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
enum Response {
    ChooseMoveAttack,
    BeforeDefense { trigger: Option<AttackTrigger>, wisp: bool },
    DodgeRoll { trigger: Option<AttackTrigger>, wisp: bool, spell: PaidResponse },
    AfterDefense,
    CastingValor { defender_id: u16, spell: PaidResponse },
    Intercept {
        #[cfg_attr(feature = "ecs-replay", serde(with = "crate::ecs::snapshot::decimal_u64"))]
        options: u64,
    },
    Defend {
        #[cfg_attr(feature = "ecs-replay", serde(with = "crate::ecs::snapshot::decimal_u64"))]
        options: u64,
        #[cfg_attr(feature = "ecs-replay", serde(with = "crate::ecs::snapshot::decimal_u64"))]
        selected: u64,
    },
    Stay,
    Britomart { cost: u8, selected: Option<crate::catalog::britomart::Rescue> },
    Allocate { first_strike: bool, remaining: i16 },
    PreventDamage { chooser: PlayerId },
    /// Interrogator: the struck player may pay 3 life instead of a draw.
    Interrogate { payer: PlayerId, life:i16 },
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum AttackTrigger {
    #[cfg_attr(feature = "ecs-replay", serde(rename = "Baldassare"))]
    Plunder(#[cfg_attr(feature = "ecs-replay", serde(skip))] usize),
    #[cfg_attr(feature = "ecs-replay", serde(rename = "SirKay"))]
    UntapAgainstWeaker,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Battle {
    #[cfg_attr(feature="ecs-replay", serde(skip_serializing_if="std::ops::Not::not"))]
    allied_target: bool,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    multiple: Option<Box<MultipleTargets>>,
    attacker: Option<u16>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    combat_site: Option<u32>,
    attacker_player: PlayerId,
    target: Option<AttackTarget>,
    at: Loc,
    defenders: SmallVec<[u16; 12]>,
    target_stays: bool,
    assignments: SmallVec<[(u16, i16); 4]>,
    first_strikers: SmallVec<[u16; 4]>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    strike_pass: Option<Box<StrikePass>>,
    response: Response,
    after_intercept: Option<u16>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    raid_attack: bool,
    /// A spell started this fight and continues once it ends.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    then_spell: bool,
    combat_frame: CombatFrame,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct CombatFrame {
    id: FrameId,
    decision: Option<DecisionId>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum EvasionReturn {
    DodgeRoll { wisp: bool, spell: PaidResponse },
    Wisp,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Continuation {
    FinishAttackTriggers { battle: Battle, trigger: Option<AttackTrigger> },
    AfterAttackDraws(Battle),
    FinishDodgeRoll {
        battle: Battle,
        trigger: Option<AttackTrigger>,
        wisp: bool,
        spell: PaidResponse,
        moved: Option<Loc>,
    },
    DodgeRollAfterFire {
        battle: Battle,
        trigger: Option<AttackTrigger>,
        wisp: bool,
        spell: PaidResponse,
        dest: Loc,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
        from: Option<Loc>,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "crate::movement::CrossingDamage::is_empty"))]
        crossings: crate::movement::CrossingDamage,
    },
    EvasionArrival {
        battle: Battle,
        trigger: Option<AttackTrigger>,
        after: EvasionReturn,
        dest: Loc,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
        relocation: Option<Box<crate::movement::RelocationHooks>>,
    },
    NormalStrike(Battle),
    FinishStrikePass { battle: Battle, first_strike: bool },
    FinishIntercept(u16),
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
        trigger: Option<AttackTrigger>,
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
            trigger,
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
            Self::FinishAttackTriggers { battle, trigger } => {
                finish_attack_triggers::<TRACE, R>(state, battle, trigger, registry, trace)
            }
            Self::DodgeRollAfterFire { battle, trigger, wisp, spell, dest, from, mut crossings } => {
                let owner = battle.suspended_frame();
                if crossings.advance::<TRACE, R>(state, registry, trace) {
                    crate::resolution::death::suspend_combat(
                        state, owner, Self::DodgeRollAfterFire { battle, trigger, wisp, spell, dest, from, crossings },
                    );
                    return;
                }
                let from = from.unwrap_or(battle.at);
                Self::evade(state, battle, trigger, EvasionReturn::DodgeRoll { wisp, spell }, from, dest)
                    .resume::<TRACE, R>(state, registry, trace);
            }
            Self::EvasionArrival { battle, trigger, after, dest, mut relocation } => {
                let owner = battle.suspended_frame();
                if let Some(hooks) = relocation.as_mut() {
                    if hooks.advance::<TRACE, R>(state, registry, trace) {
                        crate::resolution::death::suspend_combat(
                            state, owner, Self::EvasionArrival { battle, trigger, after, dest, relocation },
                        );
                        return;
                    }
                    if !crate::resolution::death::wait_for_arrival(state) {
                        check_state_based_with::<TRACE, R>(state, registry, trace);
                    }
                }
                let next = match after {
                    EvasionReturn::DodgeRoll { wisp, spell } => {
                        Self::FinishDodgeRoll { battle, trigger, wisp, spell, moved: Some(dest) }
                    }
                    EvasionReturn::Wisp => Self::FinishAttackTriggers { battle, trigger },
                };
                next.settle_then_resume::<TRACE, R>(owner, state, registry, trace);
            }
            Self::FinishDodgeRoll { battle, trigger, wisp, spell, moved } => {
                if let Some(dest) = moved
                    && let Some(id) = battle.target_unit()
                {
                    crate::catalog::vaults::stopped::<TRACE>(state, id, battle.at, dest, trace);
                    if let Some(draw) = state.declared_draw.as_mut() {
                        draw.suspend(crate::resolution::declared_draw::Continuation::Combat(Box::new(
                            Self::FinishDodgeRoll { battle, trigger, wisp, spell, moved: None },
                        )));
                        return;
                    }
                }
                spell.finish(state);
                // The paid Dodge Roll still owns the attack continuation.
                if spell.copy_caster.is_none() {
                    offer_attack_responses::<TRACE, R>(state, battle, trigger, wisp, registry, trace);
                }
            }
            Self::FinishStrikePass { battle, first_strike } => {
                finish_pass::<TRACE, R>(state, battle, first_strike, registry, trace)
            }
            Self::NormalStrike(battle) => {
                start_pass::<TRACE, R>(state, battle, false, registry, trace)
            }
            Self::FinishIntercept(mover) => offer_intercept(state, mover),
            Self::FinishSpellFight => crate::catalog::special_actions::fight_done::<TRACE, R>(state, registry, trace),
            Self::Defend(defense) => defense.resume::<TRACE, R>(state, registry, trace),
            Self::AfterDefense(battle) => offer_defense_responses::<TRACE, R>(state, battle, registry, trace),
        }
    }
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
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct MultipleTargets {
    victims: Vec<u16>,
    current: usize,
    fighters: Vec<u16>,
}

impl Battle {
    fn additional_targets<'a>(&'a self, state: &'a GameState, attacker: &'a Unit)
        -> impl Iterator<Item = AttackTarget> + 'a
    {
        state.units.iter().filter(move |u| {
            self.multiple.as_ref().is_some_and(|m| matches!(attacker.card.battle_rule(),Some(BattleRule::AttackUnits{limit}) if m.victims.len()<limit) && !m.victims.contains(&u.id))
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
            combat_site: None,
            multiple: None,
            defenders: SmallVec::new(),
            target_stays: true,
            assignments: SmallVec::new(),
            first_strikers: SmallVec::new(),
            strike_pass: None,
            response,
            after_intercept: None,
            raid_attack: false,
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

    pub(crate) fn player(&self) -> PlayerId {
        match self.response {
            Response::BeforeDefense { .. } | Response::DodgeRoll { .. }
            | Response::AfterDefense | Response::CastingValor { .. }
            | Response::Intercept { .. } | Response::Defend { .. } | Response::Stay => {
                1 - self.attacker_player
            }
            Response::ChooseMoveAttack | Response::Britomart { .. } | Response::Allocate { .. } => self.attacker_player,
            Response::PreventDamage { chooser } => chooser,
            Response::Interrogate { payer, .. } => payer,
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

    fn fighters(&self, state: &GameState) -> StackVec<u16, 40> {
        let target = self.target_unit().filter(|_| self.target_stays);
        let mut active = StackVec::new();
        for id in self.defenders.iter().copied().chain(target) {
            if state.unit_index(id).is_some_and(|index| {
                let unit = state.units[index];
                geometry::occupies(state, &unit, self.at)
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
    state.battle = Some(battle);
}

fn take_response(state: &mut GameState) -> Battle {
    let mut battle = state.battle.take().expect("combat response pending");
    battle.combat_frame.decision.take().expect("combat decision pending");
    battle
}

pub(crate) fn resume_dodge_roll_cast(state: &mut GameState) {
    let battle = state.battle.take().expect("Dodge Roll cast owns an attack");
    publish_dodge_roll(state, battle);
}

pub(crate) fn publish_dodge_roll(state: &mut GameState, battle: Battle) {
    debug_assert!(matches!(battle.response, Response::DodgeRoll { .. }));
    publish(state, battle);
}

pub(crate) fn resume_valor_cast<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let battle = state.battle.take().expect("Valor cast owns a defense");
    finish_valor_cast::<TRACE, R>(state, battle, true, registry, trace);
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
    let Response::DodgeRoll { trigger, wisp, spell } = battle.response else {
        unreachable!("Dodge Roll cast owns an attack");
    };
    Continuation::FinishDodgeRoll { battle, trigger, wisp, spell, moved: None }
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
    let masks = state.reachable_by(unit, terrain, state.movement_range(unit));
    let mut destinations = StackVec::<Loc, { NUM_SQUARES * 4 }>::new();
    if unit.footprint.is_none() {
        // Free steps extend the walk beyond the unit's movement allowance.
        let surface = bit(unit.sq) | masks[Region::Surface as usize];
        if masks[destination.region as usize] & bit(destination.sq) != 0
            || ((crate::catalog::minion_restrictions::has_free_steps(unit)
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

fn defender_mask(state: &GameState, source: Option<&Unit>, battle: &Battle) -> u64 {
    if let Some(attacker) = source
        && battle.target_unit().is_some()
        && !attacker.silenced
        && attacker.card.def().keywords.has(Keywords::CANNOT_BE_DEFENDED)
    {
        return 0;
    }
    if battle
        .target_unit()
        .is_some_and(|id| {
            state.unit_index(id).is_some_and(|slot| {
                crate::catalog::sites_auras::sphere_blocks_defend(state, &state.units[slot])
            })
        })
    {
        return 0;
    }

    let player = 1 - battle.attacker_player;
    let terrain = state.terrain_masks();
    let mut ready = 0u64;
    let mut riders = 0u64;
    for (slot, unit) in state.units.iter().enumerate() {
        if Some(unit.id) == battle.target_unit()
            || battle.multiple.as_ref().is_some_and(|m| m.victims.contains(&unit.id) || m.fighters.contains(&unit.id))
            || !can_move_or_attack(state, player, unit)
            || source.is_some_and(|attacker| !state.can_see_unit(unit, attacker))
        {
            continue;
        }
        let printed = unit.card.def().keywords;
        if !unit.silenced && printed.has(Keywords::CANNOT_DEFEND) {
            continue;
        }
        if unit.carried_by.is_some() {
            riders |= 1 << slot;
        } else if geometry::occupies(state, unit, battle.at)
            || ((unit.silenced || !printed.has(Keywords::CANNOT_MOVE_TO_DEFEND))
                && defense_destinations(state, unit, battle.at, terrain).next().is_some())
        {
            ready |= 1 << slot;
        }
    }
    // A passenger can defend only when its carrier can join it.
    state.realm.with_riders(ready, ready | riders)
}

fn all_carriers_chosen(state: &GameState, units: u64) -> bool {
    state.units.iter().enumerate().all(|(slot, unit)| {
        units & (1 << slot) == 0
            || unit.carried_by.is_none_or(|carrier| {
                state
                    .unit_index(carrier)
                    .is_some_and(|parent| units & (1 << parent) != 0)
            })
    })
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
    let attacker = state.units[index];
    if battle.multiple.is_none() && !attacker.silenced && matches!(attacker.card.battle_rule(), Some(BattleRule::AttackUnits{limit:2..}))
        && let Some(first) = battle.target_unit()
    {
        battle.multiple = Some(Box::new(MultipleTargets { victims: vec![first], ..Default::default() }));
        if battle.additional_targets(state, &attacker).next().is_some() {
            battle.response = Response::ChooseMoveAttack;
            publish(state, battle);
            return;
        }
    }
    battle.raid_attack = matches!(attacker.card.plunder_rule(),Some(crate::generated_rule_permissions::PlunderRule::OnEnemyAttackKill {..}));
    let target_unit = battle.target_unit().and_then(|id| state.unit_index(id)).map(|slot| state.units[slot]);
    let trigger = if attacker.silenced || attacker.is_disabled() {
        None
    } else {
        attacker.card.attack_trigger(|| target_unit.is_some_and(|target| {
            !target.is_avatar && i32::from(state.unit_attack(&target)) + i32::from(state.unit_defence(&target))
                < 2 * i32::from(state.unit_attack(&attacker))
        }))
    };
    if let Some(target) = &target_unit {
        crate::catalog::minion_drags::on_attack_declared(state, attacker.id, target.id);
    }
    let wisp = target_unit.is_some_and(|target| {
        target.card.battle_rule()==Some(BattleRule::TeleportWhenAttackedNearby) && !target.silenced && !target.is_disabled()
    });
    if let Some(target) = &target_unit {
        crate::catalog::minion_flights::on_attacked(state, attacker.controller, target);
    }
    offer_attack_responses::<TRACE, R>(state, battle, trigger, wisp, registry, trace);
}

fn offer_attack_responses<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, mut battle: Battle, trigger: Option<AttackTrigger>, wisp: bool,
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    if let Some(unit) = battle.attacked_ally(state) {
        let wisp = wisp && !unit.is_disabled() && !unit.silenced
            && evasion_destinations(state, &unit, true).next().is_some();
        if wisp
            || combat_magic::attack_responses(state, unit.controller).next().is_some()
            || crate::catalog::minion_drags::witherwing_heroes(state, &unit).next().is_some()
        {
            battle.response = Response::BeforeDefense { trigger, wisp };
            publish(state, battle);
            return;
        }
    }
    finish_attack_triggers::<TRACE, R>(state, battle, trigger, registry, trace);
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
    let area = if (!teleport && unit.cage().is_some())
        || crate::movement::protected_from_forced_move(state, unit.controller, unit)
    {
        0
    } else if state.meets_entry_limit(unit) {
        area & !terrain.three_power_entry_bans
    } else {
        area
    };
    let extra_void = if teleport && unit.region != Region::Void { area & terrain.void } else { 0 };
    let mut destinations = StackVec::<Loc, 20>::new();
    for (region, squares) in [(unit.region, area & region_squares), (Region::Void, extra_void)] {
        for sq in geometry::squares(squares) {
            let to = Loc { sq, region };
            if unit.footprint.is_none() && !crate::catalog::sites_auras::sphere_blocks_entry(state, unit, bit(sq))
                || unit.footprint.is_some() && if teleport {
                geometry::legal_placement(state, unit, to, terrain)
            } else {
                geometry::may_force_to(state, unit, to, terrain)
            } {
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
    battle: Battle,
    trigger: Option<AttackTrigger>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        return;
    }
    let Some(index) = battle.attacker.and_then(|id| state.unit_index(id)) else { return };
    let attacker = state.units[index];
    match trigger {
        Some(AttackTrigger::Plunder(count)) => {
            crate::catalog::plunder::discard::<TRACE>(state, attacker.card, 1 - battle.attacker_player, count, trace);
        }
        Some(AttackTrigger::UntapAgainstWeaker) => state.untap_at(index),
        None => {}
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
    if let Some(target) = battle.target {
        battle.target_stays = match target {
            AttackTarget::Unit(id) | AttackTarget::UnitAt { unit_id: id, .. } => state
                .unit_index(id)
                .is_some_and(|slot| attack_permitted(state, &attacker, battle.at, &state.units[slot], battle.allied_target)),
            AttackTarget::Site | AttackTarget::SiteAt(_) => site_target_allowed(state, &attacker, battle.at),
        };
    }
    let blocked = undefendable || crate::catalog::site_triggers::dread_thicket_blocks_defense(state, &attacker);
    let options = if blocked {
        0
    } else {
        defender_mask(state, Some(&attacker), &battle)
    };
    let available = !blocked && (options != 0 || site::can_defend(state, &battle));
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
        battle.response = Response::Defend {
            options,
            selected: 0,
        };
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
    let airborne = state.unit_keywords(&mover).has(Keywords::AIRBORNE);
    let mut options = 0u64;
    for (slot, enemy) in state.units.iter().enumerate() {
        if can_move_or_attack(state, 1 - mover.controller, enemy)
            && state.can_see_unit(enemy, &mover)
            && interception_location(state, &mover, enemy).is_some()
            && (enemy.silenced || !enemy.card.def().keywords.has(Keywords::CANNOT_INTERCEPT))
            && (!airborne
                || state.unit_keywords(enemy).has(Keywords::AIRBORNE)
                || crate::combat::projectile::ranged_range(state, enemy) > 0)
        {
            options |= 1 << slot;
        }
    }
    if options != 0 {
        let battle = Battle::new(state, mover, None, Response::Intercept { options });
        publish(state, battle);
    }
}

fn interception_location(state: &GameState, mover: &Unit, enemy: &Unit) -> Option<Loc> {
    geometry::locations(state, mover).find(|&at| {
        geometry::occupies(state, enemy, at) && !crate::turn::aura::blocks_combat(state, at)
    })
}

pub(crate) fn response_actions(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    let Some(battle) = &state.battle else { return };
    if player != battle.player() {
        return;
    }
    match battle.response {
        Response::BeforeDefense { wisp, .. } => {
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
            for (slot, unit) in state.units.iter().enumerate() {
                if options & (1 << slot) != 0 {
                    out.push(Action::Intercept {
                        unit_id: Some(unit.id),
                    });
                }
            }
        }
        Response::Defend { options, selected } => {
            if site::can_defend(state, battle) { out.push(Action::DefendWithSite); }
            let no_alone = crate::catalog::minion_combat::enemies_cannot_defend_alone(state, player);
            if !no_alone || selected.count_ones() != 1 {
                out.push(Action::Defend { units: selected });
            }
            let mut additional = options & !selected;
            if additional.count_ones() > 1 {
                // Common shortcut. Other groups can be selected one defender at a time.
                out.push(Action::Defend { units: options });
            }
            while additional != 0 {
                let slot = additional.trailing_zeros() as usize;
                let bit = 1 << slot;
                additional &= !bit;
                let units = selected | bit;
                if all_carriers_chosen(state, units) {
                    if !no_alone || units.count_ones() != 1 {
                        out.push(Action::Defend { units });
                    }
                    if options & !units != 0 {
                        out.push(Action::ChooseDefender {
                            unit_id: state.units[slot].id,
                        });
                    }
                }
            }
        }
        Response::Stay => {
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
            if battle.combat_site.is_some() && battle.attacker.is_some() { out.push(Action::StrikeDefendingSite); }
            for &target_id in &battle.fighters(state) {
                if !battle.assignments.iter().any(|&(id, _)| id == target_id) {
                    for amount in 1..=remaining {
                        out.push(Action::AllocateDamage { target_id, amount });
                    }
                }
            }
        }
        Response::Interrogate { payer, life } => {
            if crate::catalog::collection_access::can_pay_interrogator(state, payer, life) {
                out.push(Action::ChoosePayment { pay: true });
            }
            out.push(Action::ChoosePayment { pay: false });
        }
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
) -> Result<(), &'static str> {
    let battle = state.battle.as_ref().ok_or("no pending combat")?;
    if battle.player() != player {
        return Err("another player must respond to combat");
    }
    match (battle.response, action) {
        (Response::Defend { .. }, Action::DefendWithSite) => return site::defend(state),
        (Response::Allocate { remaining, .. }, Action::StrikeDefendingSite)
            if battle.combat_site.is_some() && battle.attacker.is_some() => {
                let battle = take_response(state);
                site::finish::<TRACE,R>(state, battle, remaining, registry, trace);
            }
        (Response::BeforeDefense { trigger, .. }, Action::PassAttackResponses) => {
            let battle = take_response(state);
            finish_attack_triggers::<TRACE, R>(state, battle, trigger, registry, trace);
        }
        (Response::BeforeDefense { trigger, .. }, Action::ChooseEntity { entity_id: Some(hero) }) => {
            let unit = battle.attacked_ally(state).ok_or("no attacked ally")?;
            if !crate::catalog::minion_drags::witherwing_heroes(state, &unit).any(|id| id == hero) {
                return Err("Witherwing Hero cannot save that minion");
            }
            let battle = take_response(state);
            crate::effects::bounce_minion(state, unit.id);
            check_state_based_with::<TRACE, R>(state, registry, trace);
            finish_attack_triggers::<TRACE, R>(state, battle, trigger, registry, trace);
        }
        (Response::BeforeDefense { trigger, wisp }, Action::CastResponse { source, caster_id, target: ResponseTarget::AttackedAlly }) => {
            battle.attacked_ally(state).ok_or("no attacked ally")?;
            let cast = combat_magic::plan_response(state, player, source, caster_id, combat_magic::Window::AllyAttacked)?;
            let origin = cast.origin();
            let mut battle = take_response(state);
            let spell = cast.commit::<TRACE>(state, trace);
            crate::catalog::equipment_rules::on_card_played_for_throne(state, player, spell.card);
            battle.response = Response::DodgeRoll { trigger, wisp, spell };
            if let Some(reactions) = crate::casting::reactions::combat_sources(state, origin, None) {
                reactions.dodge_roll::<TRACE, R>(state, battle, registry, trace);
                return Ok(());
            }
            // The attack retains the paid spell while its cast trigger resolves.
            state.battle = Some(battle);
            crate::ecs::forms::cast::<TRACE, R>(
                state, player, crate::ecs::forms::Spell::DodgeRoll, registry, trace,
            );
        }
        (Response::DodgeRoll { trigger, wisp, spell }, Action::Evade { dest }) => {
            let unit = if let Some(dest) = dest {
                let unit = battle.attacked_ally(state).ok_or("no attacked ally")?;
                if !evasion_destinations(state, &unit, false).any(|candidate| candidate == dest) {
                    return Err("illegal Dodge Roll destination");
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
                state.relocate_unit(index, dest.sq, dest.region, false);
                if TRACE {
                    trace.push(TraceHit { card: unit.card, controller: player, hook_kind: HookKind::ForcedMove { mover: unit.id, to: dest } });
                }
                let crossings = walls.single(state, index);
                let from = (from != battle.at).then_some(from);
                Continuation::DodgeRollAfterFire { battle, trigger, wisp, spell, dest, from, crossings }
                    .resume::<TRACE, R>(state, registry, trace);
                return Ok(());
            }
            let owner = battle.suspended_frame();
            Continuation::FinishDodgeRoll { battle, trigger, wisp, spell, moved: dest }
                .settle_then_resume::<TRACE, R>(owner, state, registry, trace);
        }
        (Response::BeforeDefense { trigger, wisp: true }, Action::Evade { dest }) => {
            if let Some(dest) = dest {
                let id = battle.target_unit().ok_or("no Wisp")?;
                let index = state.unit_index(id).ok_or("no Wisp")?;
                let unit = state.units[index];
                if !evasion_destinations(state, &unit, true).any(|candidate| candidate == dest) {
                    return Err("illegal Wisp destination");
                }
                let battle = take_response(state);
                crate::catalog::cage::teleport_unit(state, index, dest);
                if TRACE {
                    trace.push(TraceHit { card: unit.card, controller: player, hook_kind: HookKind::Teleport { mover: id, to: dest } });
                }
                let from = battle.at;
                Continuation::evade(state, battle, trigger, EvasionReturn::Wisp, from, dest)
                    .resume::<TRACE, R>(state, registry, trace);
            } else {
                let battle = take_response(state);
                offer_attack_responses::<TRACE, R>(state, battle, trigger, false, registry, trace);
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
            take_response(state);
        }
        (Response::Intercept { options }, Action::Intercept { unit_id: Some(id) }) => {
            let index = state.unit_index(id).ok_or("no such interceptor")?;
            if options & (1 << index) == 0 {
                return Err("illegal interception");
            }
            let mover_id = battle.attacker.ok_or("no mover")?;
            let mover = state.units[state.unit_index(mover_id).ok_or("no mover")?];
            let at = interception_location(state, &mover, &state.units[index])
                .ok_or("no shared interception location")?;
            let mut fight = take_response(state);
            fight.at = at;
            fight.attacker = Some(id);
            fight.attacker_player = player;
            fight.target = Some(AttackTarget::Unit(mover_id));
            fight.after_intercept = Some(mover_id);
            state.units[index].tapped = true;
            start_fight::<TRACE, R>(state, fight, registry, trace);
        }

        (Response::Defend { options, selected }, Action::ChooseDefender { unit_id }) => {
            let bit = 1u64 << state.unit_index(unit_id).ok_or("no such defender")?;
            if options & bit == 0
                || selected & bit != 0
                || !all_carriers_chosen(state, selected | bit)
            {
                return Err("illegal defender");
            }
            let mut battle = take_response(state);
            battle.response = Response::Defend {
                options,
                selected: selected | bit,
            };
            publish(state, battle);
        }
        (Response::Defend { options, selected }, Action::Defend { units }) => {
            if units & !options != 0
                || units & selected != selected
                || !all_carriers_chosen(state, units)
                || (crate::catalog::minion_combat::enemies_cannot_defend_alone(state, player)
                    && units.count_ones() == 1)
            {
                return Err("illegal defense group");
            }
            let battle = take_response(state);
            Defense::new(state, battle, units).resume::<TRACE, R>(state, registry, trace);
        }
        (Response::AfterDefense, Action::PassDefenseResponses) => {
            let battle = take_response(state);
            finish_defense::<TRACE, R>(state, battle, registry, trace);
        }
        (Response::AfterDefense, Action::CastResponse { source, caster_id, target: ResponseTarget::Defender(defender_id) }) => {
            battle.defender(state, defender_id).ok_or("choose an ally that defended")?;
            let cast = combat_magic::plan_response(state, player, source, caster_id, combat_magic::Window::AllyDefends)?;
            let origin = cast.origin();
            let mut battle = take_response(state);
            let spell = cast.commit::<TRACE>(state, trace);
            crate::catalog::equipment_rules::on_card_played_for_throne(state, player, spell.card);
            battle.response = Response::CastingValor { defender_id, spell };
            if let Some(reactions) = crate::casting::reactions::combat_sources(state, origin, Some(defender_id)) {
                reactions.valor::<TRACE, R>(state, battle, registry, trace);
            } else {
                state.battle = Some(battle);
                crate::ecs::forms::cast::<TRACE, R>(state, player, crate::ecs::forms::Spell::Valor, registry, trace);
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
            let attacker = battle.britomart_at(state).ok_or("no rescue at the attacked site")?;
            let rescue = crate::catalog::britomart::choices(state, attacker)
                .find(|choice| choice.owner == owner && choice.index == index)
                .ok_or("choose a Mortal in Dame Britomart's cemetery")?;
            if state.available_mana(player) < u16::from(cost) {
                return Err("not enough mana for cemetery access");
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
            let attacker = battle.britomart_at(state).ok_or("no rescue at the attacked site")?;
            if !crate::catalog::britomart::choices(state, attacker).any(|choice| choice == rescue) {
                return Err("selected rescue is no longer available");
            }
            if state.available_mana(player) < u16::from(cost) {
                return Err("not enough mana for cemetery access");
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
        (
            Response::Allocate {
                first_strike,
                remaining,
            },
            Action::AllocateDamage { target_id, amount },
        ) => {
            let fighters = battle.fighters(state);
            if amount <= 0
                || amount > remaining
                || !fighters.contains(&target_id)
                || battle.assignments.iter().any(|&(id, _)| id == target_id)
            {
                return Err("illegal combat damage assignment");
            }
            let mut battle = take_response(state);
            battle.assignments.push((target_id, amount));
            let remaining = remaining - amount;
            if battle.combat_site.is_some() && battle.attacker.is_some() {
                if remaining > 0 && fighters.len() > battle.assignments.len() {
                    battle.response = Response::Allocate { first_strike, remaining };
                    publish(state, battle);
                } else {
                    site::finish::<TRACE,R>(state, battle, remaining, registry, trace);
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
                site::finish::<TRACE,R>(state, battle, 0, registry, trace);
            } else {
                resolve_pass::<TRACE, R>(state, battle, first_strike, registry, trace);
            }
        }
        (Response::PreventDamage { chooser }, Action::ChooseDamagePrevention { unit_id, effect }) => {
            let pass = battle.strike_pass.as_ref().expect("pending strike damage");
            if !prevention_choices(&pass.hits, chooser)
                .any(|choice| choice.unit_id == unit_id && choice.effects(state).any(|option| option == effect))
            {
                return Err("illegal strike damage prevention");
            }
            let mut battle = take_response(state);
            let mut pass = battle.strike_pass.take().unwrap();
            choose_prevention(state, &mut pass.hits, unit_id, effect);
            advance_pass::<TRACE, R>(state, battle, *pass, registry, trace);
        }
        (Response::Interrogate { payer, life }, Action::ChoosePayment { pay }) => {
            if pay && !crate::catalog::collection_access::can_pay_interrogator(state, payer, life) {
                return Err("not enough life to pay Interrogator");
            }
            let mut battle = take_response(state);
            let pass = battle.strike_pass.take().expect("pending strike pass");
            crate::catalog::collection_access::resolve_interrogation::<TRACE>(state, payer, life, pay, trace);
            interrogate_then_settle::<TRACE, R>(state, battle, *pass, registry, trace);
        }
        _ => return Err("expected a combat response"),
    }
    Ok(())
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Defense {
    battle: Battle,
    picks: StackVec<(u16, Option<u16>), 40>,
    next: usize,
    pub(crate) walking: Option<Walk>,
    arrived: Option<u16>,
}

impl Defense {
    pub(crate) fn suspended_frame(&self) -> FrameId {
        self.battle.suspended_frame()
    }

    fn new(state: &GameState, battle: Battle, units: u64) -> Self {
        let mut picks = StackVec::new();
        for (slot, unit) in state.units.iter().enumerate() {
            if units & (1 << slot) != 0 {
                picks.push((unit.id, unit.carried_by));
            }
        }
        Self {
            battle,
            picks,
            next: 0,
            walking: None,
            arrived: None,
        }
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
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
                if self.walking.is_some()
                    && (state.death_flow.is_some() || crate::resolution::death::executing_wave(state))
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
            let Some(&(id, carrier)) = self.picks.get(self.next) else {
                break;
            };
            self.next += 1;
            if carrier.is_some() {
                continue;
            }
            let Some(index) = state.unit_index(id) else {
                continue;
            };
            let unit = state.units[index];
            if geometry::occupies(state, &unit, self.battle.at) {
                add_arrived_defender(state, &mut self.battle, id);
            } else if let Some(path) = defense_destinations(state, &unit, self.battle.at, state.terrain_masks())
                .filter_map(|at| shortest_path(state, &unit, at))
                .min_by_key(|path| path.steps().count())
            {
                state.units[index].tapped = true;
                self.walking = Some(Walk::new(id, path));
            }
        }
        // Passengers join after their carriers, including nested rides.
        loop {
            let count = self.battle.defenders.len();
            for &(id, carrier) in &self.picks {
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
        offer_defense_responses::<TRACE, R>(state, self.battle, registry, trace);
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
    if (!battle.defenders.is_empty() || (battle.combat_site.is_some() && battle.attacker.is_some())) && battle.target_stays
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
        if !unit.is_disabled() && geometry::occupies(state, &unit, battle.at) {
            let unit = &mut state.units[index];
            unit.tapped = true;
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
            battle.target_stays = true;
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
        damage_site(state, battle.at.sq, power, &source);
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
    if fighters.is_empty() {
        finish_fight::<TRACE, R>(state, &battle, registry, trace);
        return;
    }
    if first_strike {
        for id in std::iter::once(attacker.id).chain(fighters.iter().copied()) {
            crate::catalog::minion_restrictions::on_fight(state, id);
        }
    }
    let lance_bonus = crate::catalog::lance::bonus(state, attacker.id);
    if strikes_in_pass(state, &battle, &attacker, first_strike, lance_bonus) {
        let power = state.unit_attack(&attacker).saturating_add(lance_bonus);
        if power > 0 && fighters.len() > 1 {
            battle.response = Response::Allocate {
                first_strike,
                remaining: power,
            };
            publish(state, battle);
            return;
        }
        if power > 0 {
            battle.assignments.push((fighters[0], power));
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
        return;
    }
    if let Some(mover) = battle.after_intercept {
        if state.death_flow.is_some() {
            crate::resolution::death::suspend_combat(state, battle.suspended_frame(), Continuation::FinishIntercept(mover));
        } else {
            offer_intercept(state, mover);
        }
    }
}

fn strikes_in_pass(
    state: &GameState, battle: &Battle, unit: &Unit, first_strike: bool, lance_bonus: i16,
) -> bool {
    !unit.is_disabled() && if first_strike {
        lance_bonus > 0
            || state.unit_keywords(unit).has(Keywords::STRIKE_FIRST)
            || (!unit.silenced && unit.twin_of.is_some_and(|original| {
                if Some(unit.id) == battle.attacker {
                    battle.fighters(state).contains(&original)
                } else {
                    battle.attacker == Some(original)
                }
            }))
            || (Some(unit.id) == battle.attacker
                && crate::catalog::minion_combat::strikes_first_while_attacking(unit))
    } else {
        !battle.first_strikers.contains(&unit.id)
    }
}

/// A strike still happened if damage was prevented or redirected. Only
/// positive contributions to a settled hit are eligible for damage credit.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct StrikeOutcome {
    source: u16,
    target: u16,
    credit_to: Option<u16>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct StrikePass {
    first_strike: bool,
    hits: StackVec<Option<Impact>, { crate::state::UNIT_CAPACITY }>,
    outcomes: StackVec<StrikeOutcome, { 2 * crate::state::UNIT_CAPACITY }>,
    spent_lances: StackVec<u16, { crate::state::UNIT_CAPACITY }>,
    rack_triggers: Vec<crate::catalog::rack::Stretch>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "smallvec::SmallVec::is_empty"))]
    healing: smallvec::SmallVec<[StrikeHealing; 4]>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "smallvec::SmallVec::is_empty"))]
    splash: smallvec::SmallVec<[SplashDamage; 4]>,
    /// Interrogator draws owed for strikes on enemy Avatars, by drawing player.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "smallvec::SmallVec::is_empty"))]
    interrogations: smallvec::SmallVec<[(PlayerId,i16); 2]>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    credit: Option<crate::catalog::warp::StrikeCredit>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct SplashDamage {
    source_id: u16,
    sword_card: CardId,
    recipient: u16,
    amount: i16,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct StrikeHealing {
    recipient: u16,
    player: PlayerId,
    amount: i16,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct IncomingStrike {
    recipient: u16,
    source_id: u16,
    source_card: CardId,
    amount: i16,
    lethal: bool,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    healing_player: Option<PlayerId>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct PendingDamage {
    battle: Battle,
    pass: StrikePass,
    strikes: StackVec<IncomingStrike, { 2 * crate::state::UNIT_CAPACITY }>,
    retaliation_count: usize,
}

impl PendingDamage {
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
        let mut totals = [crate::damage::prevention::DamageAmount::default(); crate::state::UNIT_CAPACITY];
        let mut recipients = StackVec::<usize, { 2 * crate::state::UNIT_CAPACITY }>::new();
        let mut group = crate::damage::prevention::DamageGroup::default();
        for (index, strike) in self.strikes.iter().enumerate() {
            let hit = redirected.map_or_else(
                || crate::damage::redirect::Hit::direct(strike.recipient, strike.amount),
                |hits| hits[index],
            );
            let slot = state.unit_index(hit.recipient).expect("strike recipient remained in the realm");
            let mut amount = crate::damage::prevention::prepare_strike_in_group(
                state, slot, strike.source_card, hit.amount,
                crate::damage::prevention::UnitSource::new(strike.source_id, false), &mut group,
            );
            self.pass.outcomes.push(StrikeOutcome {
                source: strike.source_id,
                target: strike.recipient,
                credit_to: (amount.reduced > 0).then_some(hit.recipient),
            });
            if amount.reduced > 0 {
                // Each Gift of the Raven heals by itself (FAQ).
                let gifts = state.immediate_magic.heal_on_strike.iter()
                    .filter(|gift| gift.0 == strike.source_id)
                    .map(|gift| gift.1);
                for player in strike.healing_player.into_iter().chain(gifts) {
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
        group.finish(state);
        state.immediate_magic.heal_on_strike.retain(|gift| !self.strikes.iter().any(|strike| strike.source_id == gift.0));
        // Retain attack-before-retaliation offer order even though the
        // contributions were collected beginning with retaliation.
        let (retaliation, attack) = recipients.split_at(self.retaliation_count);
        for &slot in attack.iter().chain(retaliation) {
            let amount = std::mem::take(&mut totals[slot]);
            if let Some(hit) = Impact::strike(state, state.units[slot].id, amount) {
                self.pass.hits.push(Some(hit));
            }
        }
        for strike in &self.strikes {
            crate::catalog::identity_control::note_strike(state, strike.source_id, strike.recipient);
            if let Some(drawer) =
                crate::catalog::collection_access::interrogator_drawer(state, strike.source_id, strike.recipient)
            {
                self.pass.interrogations.push(drawer);
            }
        }
        // Flaming Sword splash: when a strike hits an enemy, each Flaming Sword
        // carried by the striker splashes full strike damage to each other enemy
        // at the struck unit's location.
        for strike in &self.strikes {
            let Some(struck_slot) = state.unit_index(strike.recipient) else { continue };
            let struck = state.units[struck_slot];
            let Some(source_slot) = state.unit_index(strike.source_id) else { continue };
            let source_unit = state.units[source_slot];
            if struck.controller == source_unit.controller {
                continue;
            }
            if strike.amount <= 0 {
                continue;
            }
            let sources = crate::catalog::artifacts_avatars::splash_sources(state, &source_unit);
            if sources.is_empty() {
                continue;
            }
            for other in &state.units {
                if other.id != struck.id
                    && other.controller != source_unit.controller
                    && crate::ecs::geometry::units_share_location(state, other, &struck)
                {
                    for &sword_card in &sources {
                        self.pass.splash.push(SplashDamage {
                            source_id: strike.source_id,
                            sword_card,
                            recipient: other.id,
                            amount: strike.amount,
                        });
                    }
                }
            }
        }
        advance_pass::<TRACE, R>(state, self.battle, self.pass, registry, trace);
    }
}

/// Critical Strike. Strikes made together are all the "next strike" (Codex, Multiple Simultaneous Strikes).
fn double_next_strikes(state: &mut GameState, strikes: &mut [IncomingStrike]) {
    for player in 0..2 {
        let stacks = state.immediate_magic.strike_doublings[player];
        if stacks == 0 {
            continue;
        }
        let mut struck = false;
        for strike in strikes.iter_mut() {
            let Some(source) = state.unit_index(strike.source_id)
                .map(|slot| state.units[slot])
                .filter(|unit| usize::from(unit.controller) == player)
            else {
                continue;
            };
            struck = true;
            let doubled = strike.amount.saturating_mul(1i16 << stacks.min(10));
            strike.amount = crate::catalog::equipment_rules::cap_strike_amount(state, &source, doubled);
        }
        if struck {
            state.immediate_magic.strike_doublings[player] = 0;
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
    let attacker_lances = crate::catalog::lance::bonus(state, attacker.id);
    let attacker_strikes = strikes_in_pass(state, &battle, &attacker, first_strike, attacker_lances);
    let mut strikes = StackVec::new();
    let mut pass = StrikePass {
        first_strike,
        hits: StackVec::new(),
        outcomes: StackVec::new(),
        spent_lances: StackVec::new(),
        rack_triggers: Vec::new(),
        healing: smallvec::SmallVec::new(),
        splash: smallvec::SmallVec::new(),
        interrogations: smallvec::SmallVec::new(),
        credit: None,
    };
    let fighters = battle.fighters(state);
    for &id in &fighters {
        let defender = state.unit_index(id).unwrap();
        let unit = state.units[defender];
        let keywords = state.unit_keywords(&unit);
        let lance_bonus = crate::catalog::lance::bonus(state, unit.id);
        if !crate::catalog::minion_combat::doesnt_strike_back_while_defending(&unit)
            && strikes_in_pass(state, &battle, &unit, first_strike, lance_bonus)
        {
            if first_strike {
                battle.first_strikers.push(id);
            }
            if !crate::catalog::minion_combat::takes_no_damage_while_attacking(&attacker) {
                let raw_power = state.unit_attack(&unit).saturating_add(lance_bonus)
                    .saturating_add(crate::combat::strike_modifiers::bonus_against_unit(state, &unit, &attacker));
                let power = if attacker.protected_from_card(unit.card) {
                    0
                } else {
                    let power =
                        crate::catalog::artifacts_avatars::adjust_strike_damage(state, &unit, &attacker, raw_power);
                    crate::catalog::equipment_rules::adjust_strike_damage(state, &unit, &attacker, power)
                };
                strikes.push(IncomingStrike {
                    recipient: attacker.id,
                    source_id: unit.id,
                    source_card: unit.card,
                    amount: power,
                    lethal: keywords.has(Keywords::LETHAL)
                        || crate::catalog::minion_combat::is_lethal_against(state, &unit, &attacker),
                    healing_player: crate::combat::strike_modifiers::healing_player(&unit),
                });
            }
            crate::catalog::rack::capture(state, id, attacker.id, &mut pass.rack_triggers);
            state.units[defender].interact();
            if lance_bonus > 0 {
                pass.spent_lances.push(id);
            }
        }
    }
    let retaliation_count = strikes.len();
    if attacker_strikes && first_strike {
        battle.first_strikers.push(attacker.id);
    }
    if attacker_strikes {
        let base_lethal = state.unit_keywords(&attacker).has(Keywords::LETHAL);
        let healing_player = crate::combat::strike_modifiers::healing_player(&attacker);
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
            let damage = if state.units[target].protected_from_card(attacker.card) {
                0
            } else {
                let damage = crate::catalog::artifacts_avatars::adjust_strike_damage(
                    state,
                    &attacker,
                    &state.units[target],
                    raw_damage,
                );
                crate::catalog::equipment_rules::adjust_strike_damage(
                    state,
                    &attacker,
                    &state.units[target],
                    damage,
                )
            };
            strikes.push(IncomingStrike {
                recipient: id,
                source_id: attacker.id,
                source_card: attacker.card,
                amount: damage,
                lethal,
                healing_player,
            });
            crate::catalog::rack::capture(state, attacker.id, id, &mut pass.rack_triggers);
        }
        if attacker_lances > 0 {
            pass.spent_lances.push(attacker.id);
        }
        state.units[index].interact();
    }
    double_next_strikes(state, &mut strikes);
    let pending = PendingDamage { battle, pass, strikes, retaliation_count };
    if crate::damage::redirect::has_replacements(state) {
        use crate::damage::redirect::{After, Redirect};
        let incoming = pending.strikes.clone();
        Redirect::start::<TRACE, R>(
            state,
            incoming.iter().map(|strike| (strike.recipient, strike.amount)),
            After::Combat(Box::new(pending)), registry, trace,
        );
    } else {
        pending.finish::<TRACE, R>(state, None, registry, trace);
    }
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

    let attacker = battle.attacker.expect("unit strike pass");
    let mut death_blows = 0;
    let mut credit = (battle.after_intercept.is_none()
        && (battle.raid_attack
            || state.warps.iter().any(|effect| effect.unit_id == attacker)
            || state.unit_index(attacker).is_some_and(|i| {
                crate::catalog::artifacts_avatars::tracks_attack_kill(state, &state.units[i])
                    || crate::catalog::minion_entry::tracks_attack_kill(&state.units[i])
            })))
        .then(|| crate::catalog::warp::StrikeCredit { attacker, ..Default::default() });
    for hit in pass.hits.iter().flatten().filter(|hit| hit.amount > 0) {
        let Some(target) = state.unit_index(hit.unit_id) else { continue };
        let prev_damage = state.units[target].damage;
        let defence = state.unit_defence(&state.units[target]);
        let excess = (prev_damage.saturating_add(hit.amount) - defence).max(0);
        let dealer = if hit.unit_id == attacker { 1 - battle.attacker_player } else { battle.attacker_player };
        death_blows |= crate::effects::apply_damage_by(state, target, hit.amount, hit.lethal, dealer);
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
            if source == attacker && excess > 0 {
                crate::catalog::minion_restrictions::on_attack_excess(state, source, excess);
            }
            if source == attacker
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
    crate::effects::finish_death_blows(state, death_blows);
    for splash in std::mem::take(&mut pass.splash) {
        crate::effects::deal_damage_from(state, splash.sword_card, [(splash.recipient, splash.amount)]);
        if splash.source_id == attacker
            && let Some(credit) = &mut credit
            && !credit.damaged.contains(&splash.recipient)
        {
            credit.damaged.push(splash.recipient);
        }
    }
    pass.credit = credit;
    interrogate_then_settle::<TRACE, R>(state, battle, pass, registry, trace);
}

/// Interrogator's choices follow the strike and precede the death scan.
fn interrogate_then_settle<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut battle: Battle,
    mut pass: StrikePass,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    while state.phase != Phase::Over && !pass.interrogations.is_empty() {
        let (drawer,life) = pass.interrogations.remove(0);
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

#[cfg(all(test, feature = "ecs-replay"))]
#[test]
fn attack_trigger_replay_keeps_printed_labels() {
    for (trigger, label) in [
        (AttackTrigger::Plunder(3), "Baldassare"),
        (AttackTrigger::UntapAgainstWeaker, "SirKay"),
    ] {
        assert_eq!(serde_json::to_value(trigger).unwrap(), serde_json::json!({"variant": label}));
    }
}
