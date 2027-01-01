//! Order a site, auras and pursuing units before resuming the interrupted move.
use crate::engine::{ChoicePurpose, PromptReply};
use crate::resolution::arrival_order::{self, Trigger as Arrival};
use crate::turn::order::storyline_order;
use super::{MovePath, shot::Path};
use crate::{
    ecs::geometry,
    effects::{ScriptRegistry, TraceHit},
    engine::Action,
    movement::forced::{ForcedMovement, Leg, Tail, own_shortest_routes_until},
    grid::{Loc, Region},
    state::{GameState, Phase, PlayerId},
};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Trigger {
    pub(crate) source: u16,
    target: u16,
    at: Loc,
    pub(crate) player: PlayerId,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Pursuit {
    pending: VecDeque<Pending>,
    seen: Vec<(u16, u16)>,
    routes: Vec<MovePath>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    chooser: Option<PlayerId>,
    orders: arrival_order::Orders,
    interrupted: Option<Path>,
    /// An entry whose later triggers wait for the hunt to end.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    entries: Option<Box<crate::summon::EntryBatch>>,
}

/// A new group of entry events interrupts its own movement before the
/// next step or the completion effect, even during another hunt.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
enum Pending {
    Trigger(Arrival),
    Continue(Interrupted),
}

/// Once all members of a move have entered, new triggers precede its
/// next step, vault checks, and any completion effect such as Blink's draw.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum Interrupted {
    Walk(Box<ForcedMovement>),
    Spell(Box<super::spell::AfterFire>),
    Teleport(Box<crate::catalog::cage::Arrivals>),
    Blink(crate::catalog::blink::Blink),
}

pub(crate) fn ordering_arrivals(state: &GameState) -> bool {
    state.pursuit.as_ref().is_some_and(|p| p.orders.iter().any(|order| !order.remaining().is_empty()))
}

pub(crate) fn interrupt_effect(state: &mut GameState, movement: Interrupted) {
    let batch = state.pursuit.as_mut().expect("entry triggers to order");
    batch.pending.push_front(Pending::Continue(movement));
}

pub(crate) fn cancel(state: &mut GameState) {
    if let Some(batch) = state.pursuit.take() {
        for event in batch.pending {
            if let Pending::Continue(movement) = event {
                match movement {
                    Interrupted::Walk(walk) => walk.finish_canceled(state),
                    Interrupted::Spell(spell) => spell.finish_spell(state),
                    Interrupted::Teleport(arrivals) => arrivals.finish_canceled(state),
                    Interrupted::Blink(blink) => blink.finish_canceled(state),
                }
            }
        }
        if let Some(entries) = batch.entries {
            entries.finish_canceled(state);
        }
    }
}

/// Detect a hunter once for each entering unit, even when several portions
/// of the hunter occupy this body. A later silence cannot cancel the event.
pub(crate) fn triggers(s: &GameState, target: u16, at: Loc) -> impl Iterator<Item = Trigger> + '_ {
    let mut body = None;
    s.units.iter().filter_map(move |u| {
        if !matches!(at.region, Region::Surface | Region::Underwater) || u.id == target || !u.is_alive() {
            return None;
        }
        let crate::generated_rule_permissions::WaterPursuit::FightOnArrival { enemies_only } =
            crate::abilities_layer::active_rule(s, u, crate::cards::CardId::water_pursuit)?;
        let entrant = &s.units[s.unit_index(target)?];
        if enemies_only && entrant.controller == u.controller {
            return None;
        }
        let water = *body.get_or_insert_with(|| {
            crate::catalog::minion_combat::water_body_mask(at.sq, s.terrain_masks())
        });
        if geometry::occupied_sites(s, u) & water == 0 {
            return None;
        }
        Some(Trigger { source: u.id, target, at, player: u.controller })
    })
}

/// The compact unit chooser suffices if exactly one side of the
/// encounter varies. Otherwise the choice has to identify both cards.
pub(crate) fn order_purpose(mut events: impl Iterator<Item = Trigger>) -> Option<ChoicePurpose> {
    let first = events.next()?;
    let mut same_hunter = true;
    let mut same_target = true;
    for event in events {
        same_hunter &= event.source == first.source;
        same_target &= event.target == first.target;
    }
    match (same_hunter, same_target) {
        (true, false) => Some(ChoicePurpose::OrderPursuit { source_id: first.source }),
        (false, true) => Some(ChoicePurpose::OrderHunters { target_id: first.target }),
        _ => None,
    }
}

impl Trigger {
    pub(crate) fn can_meet(self, state: &GameState) -> bool {
        state.live_unit(self.source).is_some() && present(state, self.target, self.at)
    }

    pub(crate) fn action(self, purpose: Option<ChoicePurpose>) -> Action {
        match purpose {
            Some(ChoicePurpose::OrderPursuit { .. }) => Action::ChooseUnit { unit_id: self.target },
            Some(ChoicePurpose::OrderHunters { .. }) => Action::ChooseUnit { unit_id: self.source },
            _ => Action::OrderPursuit { source_id: self.source, target_id: self.target },
        }
    }

    /// A summon already ordered this event with the other entry triggers.
    pub(crate) fn resolve(self, state: &mut GameState) {
        let batch = state.pursuit.get_or_insert_with(Default::default);
        if batch.capture(self) {
            batch.pending.push_front(Pending::Trigger(Arrival::Hunt(self)));
        }
    }
}

/// Return true when the site's abilities joined the order. Each entering
/// portion or rider can supply a different source for the same step.
pub(crate) fn enter<R: ScriptRegistry>(
    s: &mut GameState, site: crate::state::Site, visit: super::SiteVisit, together: bool, registry: &R,
) -> bool {
    let Some(index) = s.unit_index(visit.id) else { return false };
    let unit = &s.units[index];
    let hunts: smallvec::SmallVec<[_; 2]> = triggers(s, unit.id, visit.to).collect();
    let auras: smallvec::SmallVec<[_; 2]> = crate::catalog::site_modifiers::entry_auras(
        s, unit, crate::grid::bit(visit.to.sq), false,
    ).collect();
    let shared = together || unit.footprint.is_some() || unit.carried_by.is_some()
        || s.units.iter().any(|other| other.carried_by == Some(unit.id));
    let granted = crate::catalog::druid::site_entry_damage(s, site, unit.id, visit.from, visit.to);
    if !shared && hunts.is_empty() && auras.is_empty() && granted.is_none() { return false; }
    let site_acts = visit.reaction(s, site, unit, registry) != super::PrintedSiteMovement::None;
    if hunts.is_empty() {
        let count = auras.len() + usize::from(site_acts) + usize::from(granted.is_some());
        if count == 0 || (count == 1 && !shared) {
            // A sole site can run in the caller. An unopposed curse also
            // resolves immediately, even on an interrupting Shark's step.
            if let [aura] = auras.as_slice() {
                aura.resolve(s);
            }
            return false;
        }
    }
    let batch = s.pursuit.get_or_insert_with(Default::default);
    for event in hunts {
        if batch.capture(event) {
            batch.orders[usize::from(event.player)].push(Arrival::Hunt(event));
        }
    }
    for event in auras {
        let order = &mut batch.orders[usize::from(event.player)];
        if !order.remaining().iter().any(|trigger| matches!(trigger,
            Arrival::Aura(other) if other.action() == event.action()
        )) {
            order.push(Arrival::Aura(event));
        }
    }
    if granted.is_some() {
        batch.orders[usize::from(site.controller)].push(Arrival::Site {
            unit_id: visit.id, source: site.into(), region: visit.to.region, granted,
            acting: super::Acting::Site, binding: None,
        });
    }
    if site_acts {
        batch.orders[usize::from(site.controller)].push(Arrival::Moved { source: site.into(), visit });
    }
    site_acts || granted.is_some()
}

pub(crate) fn leave_token(state: &mut GameState, unit_id: u16, token: crate::cards::CardId, from: Loc) {
    let player = state.active_player;
    state.pursuit.get_or_insert_with(Default::default).orders[usize::from(player)]
        .push(Arrival::LeaveToken { unit_id, player, token, from });
}

/// Several minions left this site in one move. Its controller orders what it does.
pub(crate) fn left_together(state: &mut GameState, site: crate::state::Site, unit_id: u16) {
    state.pursuit.get_or_insert_with(Default::default).orders[usize::from(site.controller)]
        .push(Arrival::Left { source: site.into(), unit_id });
}

impl Pursuit {
    fn capture(&mut self, event: Trigger) -> bool {
        // Reciprocal pursuits cannot repeatedly trigger the same pair in one chain.
        let pair = (event.source, event.target);
        if self.seen.contains(&pair) { return false; }
        self.seen.push(pair);
        true
    }

    fn routing(&self) -> Option<Trigger> {
        match self.pending.front()? {
            Pending::Trigger(Arrival::Hunt(event)) if !self.routes.is_empty() => Some(*event),
            _ => None,
        }
    }

    fn waiting(&self) -> bool {
        !self.pending.is_empty() || self.orders.iter().any(|order| !order.remaining().is_empty())
    }

    /// RB26.10 pp. 31, 37. Finish both players' declarations before the
    /// first fight. A new step can interrupt an earlier group of hunts.
    fn order_arrivals(&mut self, state: &GameState) -> bool {
        if let Some((player, _)) = arrival_order::order_choices(state, &mut self.orders) {
            self.chooser = Some(player);
            return true;
        }
        let mut pos = 0;
        for player in storyline_order(state.active_player) {
            while let Some(event) = self.orders[usize::from(player)].next_declared() {
                self.pending.insert(pos, Pending::Trigger(event));
                pos += 1;
            }
        }
        false
    }

    fn choose(&mut self, player: PlayerId, action: Action) -> Result<(), &'static str> {
        let order = &mut self.orders[usize::from(player)];
        let purpose = arrival_order::pursuit_purpose(order);
        order.choose(|event| event.action(purpose) == action)?;
        self.chooser = None;
        Ok(())
    }
}

pub(crate) fn purpose(s: &GameState) -> Option<ChoicePurpose> {
    let batch = s.pursuit.as_ref()?;
    arrival_order::pursuit_purpose(&batch.orders[usize::from(batch.chooser?)])
}

fn present(s: &GameState, id: u16, at: Loc) -> bool {
    s.unit_index(id)
        .is_some_and(|i| s.units[i].is_alive() && geometry::occupies(s, &s.units[i], at))
}
/// A hunt concerns the entering unit once, even if several portions of it
/// share the hunter's body of water. Reaching any of those portions works.
fn contacts(s: &GameState, t: Trigger) -> smallvec::SmallVec<[Loc; 4]> {
    let Some(unit) = s.live_unit(t.target).filter(|unit| geometry::occupies(s, unit, t.at)) else {
        return smallvec::SmallVec::new();
    };
    if unit.footprint.is_none() {
        return smallvec::smallvec![t.at];
    }
    let water = crate::catalog::minion_combat::water_body_mask(t.at.sq, s.terrain_masks());
    geometry::locations(s, &unit).filter(|at| water & crate::grid::bit(at.sq) != 0).collect()
}
fn shortest(s: &GameState, t: Trigger) -> Vec<MovePath> {
    let destinations = contacts(s, t);
    if destinations.is_empty() { return vec![]; }
    let water = s.terrain_masks().water;
    own_shortest_routes_until(s, t.source,
        |unit| water & geometry::occupied_sites(s, unit) != 0,
        |unit| destinations.iter().any(|&at| geometry::occupies(s, unit, at)),
    )
}
pub(crate) fn waiting(s: &GameState) -> bool {
    s.pursuit
        .as_ref()
        .is_some_and(|b| b.interrupted.is_none() && b.waiting())
}
pub(crate) fn interrupt(s: &mut GameState, path: Path) {
    s.pursuit.as_mut().unwrap().interrupted = Some(path)
}
/// Hold the rest of an entry until every hunter it woke has fought.
pub(crate) fn hold_entries(s: &mut GameState, batch: crate::summon::EntryBatch) {
    let pursuit = s.pursuit.as_mut().expect("a waiting pursuit");
    debug_assert!(pursuit.entries.is_none());
    pursuit.entries = Some(Box::new(batch));
}
/// Whether a hunt has just been set off that an entry can wait for.
pub(crate) fn interrupts_entry(s: &GameState) -> bool {
    s.death_flow.is_none() && s.pursuit.as_ref().is_some_and(|b| b.entries.is_none() && b.waiting())
}
pub(crate) fn player(s: &GameState) -> Option<PlayerId> {
    let b = s.pursuit.as_ref()?;
    b.chooser.or_else(|| b.routing().map(|event| event.player))
}
pub(crate) fn offer(s: &GameState, out: &mut Vec<Action>) {
    let b = s.pursuit.as_ref().unwrap();
    if let Some(player) = b.chooser {
        let purpose = purpose(s);
        for event in b.orders[usize::from(player)].remaining() {
            let action = event.action(purpose);
            if !out.contains(&action) { out.push(action); }
        }
        return;
    }
    let Some(hunt) = b.routing() else { return };
    out.extend(b.routes.iter().map(|&path| Action::Pursue {
        source_id: hunt.source,
        path,
    }));
}
pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    PromptReply { player: p, action: a, registry: r, trace: tr }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    if player(s) != Some(p) {
        return Err("wrong pursuit controller");
    }
    let b = s.pursuit.as_mut().unwrap();
    if b.chooser.is_some() {
        return b.choose(p, a);
    }
    let Action::Pursue { source_id, path } = a else {
        return Err("choose a pursuit route");
    };
    let t = b.routing().ok_or("no pursuit route")?;
    if t.source != source_id || !b.routes.contains(&path) {
        return Err("invalid pursuit route");
    }
    b.routes.clear();
    b.pending.pop_front();
    follow::<TRACE, R>(s, t, path, r, tr);
    Ok(())
}
fn follow<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    mut t: Trigger,
    path: MovePath,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    let Some(source) = s.live_unit(t.source) else { return };
    let end = super::along_path(&source, path.destination().unwrap_or_else(|| super::at(&source)), path);
    let Some(at) = contacts(s, t).into_iter().find(|&at| geometry::occupies(s, &end, at)) else { return };
    t.at = at;
    let leg = Leg {
        id: t.source,
        dest: t.at,
        path: (!path.is_empty()).then_some(path),
        own_step: true,
    };
    ForcedMovement::new(t.player, [leg], Tail::Pursue(t)).run::<TRACE, R>(s, r, tr);
}
pub(crate) fn fight<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    t: Trigger,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    if present(s, t.source, t.at) && present(s, t.target, t.at) {
        let u = s.units[s.unit_index(t.source).unwrap()];
        crate::combat::fight_moved_unit::<TRACE, R>(s, u, t.target, t.at, r, tr);
    }
}
pub(crate) fn holds_entries(s: &GameState) -> bool {
    s.pursuit.as_ref().is_some_and(|b| b.entries.is_some())
}
/// Finish an entry that a hunt holds, before the effects that follow an action.
pub(crate) fn resume_entries<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    run::<TRACE, R>(s, true, r, tr);
}
pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    run::<TRACE, R>(s, false, r, tr);
}
fn run<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    entries_only: bool,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    while s.pursuit.as_ref().is_some_and(|b| !entries_only || b.entries.is_some()) && s.phase != Phase::Over && !s.has_pending_response() {
        let mut batch = s.pursuit.take().unwrap();
        let choosing = batch.order_arrivals(s);
        s.pursuit = Some(batch);
        if choosing { return; }
        let Some(next) = s.pursuit.as_mut().unwrap().pending.pop_front() else {
            // The entry interrupted any move, so it finishes first.
            if let Some(batch) = s.pursuit.as_mut().unwrap().entries.take() {
                if s.pursuit.as_ref().unwrap().interrupted.is_none() {
                    s.pursuit = None;
                }
                crate::engine::check_state_based_with::<TRACE, R>(s, r, tr);
                batch.resume::<TRACE, R>(s, r, tr);
                continue;
            }
            match s.pursuit.take().unwrap().interrupted {
                Some(Path::Attack(m)) => m.resume::<TRACE, R>(s, r, tr),
                Some(Path::Defend(d)) => d.resume::<TRACE, R>(s, r, tr),
                None => return,
            }
            continue;
        };
        match next {
            Pending::Continue(movement) => match movement {
                Interrupted::Walk(walk) => walk.resume::<TRACE, R>(s, r, tr),
                Interrupted::Spell(spell) => spell.resume::<TRACE, R>(s, r, tr),
                Interrupted::Teleport(arrivals) => arrivals.resume::<TRACE, R>(s, r, tr),
                Interrupted::Blink(blink) => {
                    s.blink = Some(blink);
                    crate::catalog::blink::resume::<TRACE, R>(s, r, tr);
                }
            },
            Pending::Trigger(Arrival::Hunt(t)) => {
                let routes = shortest(s, t);
                if routes.len() > 1 {
                    let b = s.pursuit.as_mut().unwrap();
                    b.pending.push_front(Pending::Trigger(Arrival::Hunt(t)));
                    b.routes = routes;
                    return;
                }
                if let Some(path) = routes.first() {
                    follow::<TRACE, R>(s, t, *path, r, tr);
                }
            }
            Pending::Trigger(event) => {
                event.run::<TRACE, R>(s, r, tr);
                crate::engine::check_state_based_with::<TRACE, R>(s, r, tr);
            }
        }
    }
}
