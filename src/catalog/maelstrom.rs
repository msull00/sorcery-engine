//! Turn-start pull decisions and simultaneous displacement toward a water site.

use std::collections::VecDeque;

use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::{geometry, relocate::plan_unit_displacements};
use crate::effects::{HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, OptionalEffect, Placement, UnitPlacementTarget};
use crate::grid::{Loc, Region, TerrainMasks, adjacent_mask, bit};
use crate::movement::{CrossingWalls, protected_from_forced_move};
use crate::movement::spell::{AfterFire, AfterFireTail};
use crate::state::{GameState, PlayerId, Site, UNIT_CAPACITY, Unit};

/// The connected water sites around a Maelström.
struct WaterBody {
    origin: u8,
    squares: u32,
    terrain: TerrainMasks,
}

impl WaterBody {
    fn new(terrain: TerrainMasks, origin: u8) -> Self {
        let mut squares = terrain.water & bit(origin);
        loop {
            let next = geometry::squares(squares)
                .fold(squares, |mask, square| mask | adjacent_mask(square, terrain.wrap) & terrain.water);
            if next == squares {
                break;
            }
            squares = next;
        }
        Self { origin, squares, terrain }
    }

    /// A pull takes a unit closer to the site by the shortest way, over water or not.
    fn distance(&self, square: u8) -> usize {
        crate::grid::steps_between(self.origin, square, self.terrain.wrap)
    }

    fn choices(
        &self,
        state: &GameState,
        player: PlayerId,
        unit: &Unit,
        mut offer: impl FnMut(Pull),
    ) {
        if !may_be_moved(state, player, unit) {
            return;
        }
        for from in geometry::locations(state, unit) {
            if self.squares & bit(from.sq) == 0
                || !matches!(from.region, Region::Surface | Region::Underwater)
            {
                continue;
            }
            if from.sq == self.origin {
                offer(Pull {
                    from,
                    to: from,
                    anchor: Loc {
                        sq: unit.sq,
                        region: unit.region,
                    },
                });
                continue;
            }
            for sq in geometry::squares(adjacent_mask(from.sq, self.terrain.wrap)) {
                if self.distance(sq) >= self.distance(from.sq) {
                    continue;
                }
                let to = Loc {
                    sq,
                    region: from.region,
                };
                let square = geometry::translated_square(from.sq, to.sq, unit.sq);
                let anchor = geometry::portion_location(
                    square,
                    Loc {
                        sq: unit.sq,
                        region: unit.region,
                    },
                    self.terrain,
                );
                if geometry::translation_retains_regions(unit, anchor, self.terrain)
                    && geometry::may_force_to(state, unit, anchor, self.terrain)
                {
                    offer(Pull { from, to, anchor });
                }
            }
        }
    }
}

fn may_be_moved(state: &GameState, player: PlayerId, unit: &Unit) -> bool {
    !unit.marked_for_death
        && unit.cage().is_none()
        && !state.unit_ignores_site_abilities(unit)
        && !protected_from_forced_move(state, player, unit)
}

#[derive(Clone, Copy)]
struct Pull {
    from: Loc,
    to: Loc,
    anchor: Loc,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Prompt {
    sq: u8,
    player: PlayerId,
    unit_id: Option<u16>,
}

impl AccessPayload for Prompt {
    fn source(self, state: &GameState) -> Option<crate::cards::CardId> {
        state.sites.get(usize::from(self.sq))?.map(|site| site.card)
    }

    fn player(self) -> PlayerId {
        self.player
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if player != self.player {
            return;
        }
        if let Some(unit_id) = self.unit_id {
            if let Some(index) = state.unit_index(unit_id) {
                let body = WaterBody::new(state.terrain_masks(), self.sq);
                body.choices(state, player, &state.units[index], |pull| {
                    offer(Action::ChoosePlacement {
                        placement: Some(Placement::Unit {
                            unit_id,
                            from: pull.from,
                            to: UnitPlacementTarget::TowardSite { sq: self.sq, dest: pull.to },
                        }),
                    });
                });
            }
        } else {
            let effect = OptionalEffect::PullTowardSite { sq: self.sq };
            for accept in [false, true] {
                offer(Action::ChooseOptional { effect, accept });
            }
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Maelstrom {
    player: PlayerId,
    sq: u8,
    remaining: VecDeque<u16>,
    moves: Vec<(u16, Loc)>,
    choice: Option<AccessPrompt<Prompt>>,
}

impl Maelstrom {
    pub(crate) fn prompt(&self) -> Option<&AccessPrompt<impl AccessPayload>> {
        self.choice.as_ref()
    }

    fn ask(mut self, state: &mut GameState, unit_id: Option<u16>) {
        self.choice = Some(AccessPrompt::new(
            state,
            Prompt {
                sq: self.sq,
                player: self.player,
                unit_id,
            },
        ));
        state.maelstrom = Some(Box::new(self));
    }

    fn continue_pull<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let body = WaterBody::new(state.terrain_masks(), self.sq);
        while let Some(id) = self.remaining.pop_front() {
            let Some(index) = state.unit_index(id) else {
                continue;
            };
            let mut first = None;
            let mut alternatives = false;
            body.choices(state, self.player, &state.units[index], |pull| {
                if first.is_some() {
                    alternatives = true;
                } else {
                    first = Some(pull);
                }
            });
            if alternatives {
                self.ask(state, Some(id));
                return;
            }
            if let Some(pull) = first.filter(|pull| pull.from != pull.to) {
                self.moves.push((id, pull.anchor));
            }
        }
        let mut destinations = [None; UNIT_CAPACITY];
        for (id, to) in self.moves {
            if let Some(index) = state.unit_index(id) {
                destinations[index] = Some(to);
            }
        }
        let eligible = state
            .units
            .iter()
            .enumerate()
            .fold(0u64, |mask, (index, unit)| {
                mask | (u64::from(may_be_moved(state, self.player, unit)) << index)
            });
        let walls = CrossingWalls::capture(state, body.terrain.wrap);
        let moves = plan_unit_displacements(state, &destinations, eligible)
            .expect("offered Maelström displacement")
            .commit();
        let crossings = walls.batch(&moves);
        AfterFire::crossed::<TRACE, R>(moves, Some(AfterFireTail::Cohort), crossings, false, state, registry, trace);
    }
}

pub(crate) fn is_active(state: &GameState, site: Site) -> bool {
    matches!(site.card.site_event(),Some(crate::generated_rule_permissions::SiteEvent::PullWaterBodyOneStep{..}))
        && site.controller == state.active_player
        && !site.is_rubble
        && !state.site_is_silenced(site.sq)
        && !state.acid_rain_at(site.sq)
        && !crate::courts::site_is_disabled(state, &site)
}

pub(crate) fn start<const TRACE: bool>(
    state: &mut GameState,
    site: Site,
    trace: &mut Vec<TraceHit>,
) {
    let Some(crate::generated_rule_permissions::SiteEvent::PullWaterBodyOneStep{minions_only})=site.card.site_event() else {return};
    let body = WaterBody::new(state.terrain_masks(), site.sq);
    let mut move_possible = false;
    let mut remaining = VecDeque::new();
    for unit in &state.units {
        if minions_only && unit.is_avatar {continue}
        let mut qualifies = false;
        body.choices(state, site.controller, unit, |pull| {
            qualifies = true;
            move_possible |= pull.from != pull.to;
        });
        if qualifies {
            remaining.push_back(unit.id);
        }
    }
    if !move_possible {
        return;
    }
    if TRACE {
        trace.push(TraceHit {
            card: site.card,
            controller: site.controller,
            hook_kind: HookKind::StartOfTurn,
        });
    }
    Maelstrom {
        sq: site.sq,
        player: site.controller,
        remaining,
        moves: Vec::new(),
        choice: None,
    }
    .ask(state, None);
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let site = state.maelstrom.as_ref().expect("pending Maelström").sq;
    let (accept, pull) = match action {
        Action::ChooseOptional { effect: OptionalEffect::PullTowardSite { sq }, accept }
            if sq == site => (accept, None),
        Action::ChoosePlacement {
            placement: Some(Placement::Unit {
                unit_id, from, to: UnitPlacementTarget::TowardSite { sq, dest },
            }),
        } if sq == site => {
            let index = state.unit_index(unit_id).ok_or("missing Maelström minion")?;
            let body = WaterBody::new(state.terrain_masks(), site);
            let mut found = None;
            body.choices(state, player, &state.units[index], |pull| {
                if (pull.from, pull.to) == (from, dest) {
                    found = Some(pull);
                }
            });
            (true, Some((unit_id, found.ok_or("illegal Maelström portion")?)))
        }
        _ => return Err("choose a pull or placement for this site"),
    };
    let pending = state.maelstrom.as_mut().expect("pending Maelström");
    AccessPrompt::complete(
        &mut pending.choice,
        player,
        action,
        "illegal Maelström choice",
    )?;
    let mut pending = *state.maelstrom.take().expect("accepted Maelström choice");
    if let Some((id, pull)) = pull.filter(|(_, pull)| pull.from != pull.to) {
        pending.moves.push((id, pull.anchor));
    }
    if accept {
        pending.continue_pull::<TRACE, R>(state, registry, trace);
    }
    Ok(())
}
