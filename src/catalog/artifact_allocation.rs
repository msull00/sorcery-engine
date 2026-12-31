//! Allocate distinct artifacts to minions before resolving destruction.
//! Choices are ordered by active seat, independently of realm storage order.
use crate::cards::CardId;
use crate::ecs::{geometry, prompt::PromptFrame};
use crate::effects::{EffectCtx, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, check_state_based_with};
use crate::grid::{Loc, Region};
use crate::state::{GameState, PlayerId};
use smallvec::SmallVec;

type Ids = SmallVec<[u16; 4]>;
type Choices = SmallVec<[Action; 4]>;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Allocation {
    pub(crate) source: CardId,
    remaining: Ids,
    selected: Ids,
    choosing_for: Option<u16>,
    skip_untap: bool,
}

pub(crate) type Prompt = PromptFrame<Allocation, Action>;

impl Allocation {
    pub(crate) fn start<const TRACE: bool, R: ScriptRegistry>(
        state: &mut GameState,
        source: CardId,
        amount: i16,
        skip_untap: bool,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        // Collect every source before the first damage packet. State-based
        // processing waits until the whole effect has finished.
        let sites: SmallVec<[EffectCtx; 8]> = state
            .units
            .iter()
            .filter(|u| !u.is_avatar && u.region == Region::Surface)
            .map(EffectCtx::from_unit)
            .collect();
        // Ward replaces the simultaneous batch, even when several
        // minions hit the same site. Other replacements see each packet.
        let mut protected = 0;
        for dealer in sites {
            let sq = dealer.sq;
            let square = crate::grid::bit(sq);
            if protected & square != 0 {
                continue;
            }
            if state.sites[usize::from(sq)].is_some_and(|site| site.ward) {
                protected |= square;
            }
            crate::effects::damage_site(state, sq, amount, &dealer);
        }
        let mut remaining = Ids::new();
        for seat in [state.active_player, 1 - state.active_player] {
            remaining.extend(
                state
                    .units
                    .iter()
                    .filter(|u| !u.is_avatar && u.controller == seat)
                    .map(|u| u.id),
            );
        }
        Self {
            source,
            remaining,
            selected: Ids::new(),
            choosing_for: None,
            skip_untap,
        }
        .advance::<TRACE, R>(state, registry, trace);
    }

    fn available(&self, state: &GameState, id: u16) -> Ids {
        let Some(index) = state.unit_index(id) else {
            return Ids::new();
        };
        let minion = &state.units[index];
        state
            .artifacts
            .iter()
            .filter(|a| {
                !self.selected.contains(&a.id)
                    && geometry::occupies(
                        state,
                        minion,
                        Loc {
                            sq: a.sq,
                            region: a.region,
                        },
                    )
            })
            .map(|a| a.id)
            .chain(crate::catalog::zone_choices::automatons_where(state, |at| geometry::occupies(state, minion, at))
                .into_iter().filter(|id| !self.selected.contains(id)))
            .collect()
    }

    fn assign(&mut self, id: u16, artifact: u16) {
        self.remaining.retain(|other| *other != id);
        self.selected.push(artifact);
        self.choosing_for = None;
    }

    fn ask(self, state: &mut GameState, seat: PlayerId, choices: Choices) {
        state.spell_prompts.artifact_allocation =
            Some(Box::new(PromptFrame::open(state, seat, self, choices)));
    }

    fn advance<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        while let Some(id) = self
            .choosing_for
            .or_else(|| self.remaining.first().copied())
        {
            let candidates = self.available(state, id);
            // With no distinct artifact left, choosing an already marked
            // object again cannot change the simultaneous destruction set.
            if candidates.is_empty() {
                self.remaining.retain(|other| *other != id);
                self.choosing_for = None;
                continue;
            }
            let seat = state.units[state.unit_index(id).unwrap()].controller;
            if self.choosing_for.is_none() {
                // Order matters only for minions with overlapping but
                // different domains, e.g. a minion occupying several sites.
                let mut sources = Choices::new();
                for &other in &self.remaining {
                    if state.units[state.unit_index(other).unwrap()].controller != seat {
                        break;
                    }
                    let other_choices = self.available(state, other);
                    if other_choices != candidates
                        && other_choices.iter().any(|art| candidates.contains(art))
                    {
                        sources.push(Action::ChooseUnit { unit_id: other });
                    }
                }
                if !sources.is_empty() {
                    sources.insert(0, Action::ChooseUnit { unit_id: id });
                    self.ask(state, seat, sources);
                    return;
                }
            }
            if candidates.len() == 1 {
                self.assign(id, candidates[0]);
                continue;
            }
            self.choosing_for = Some(id);
            let choices = candidates
                .into_iter()
                .map(|artifact_id| Action::ChooseArtifact {
                    artifact_id: Some(artifact_id),
                })
                .collect();
            self.ask(state, seat, choices);
            return;
        }
        crate::ecs::lifecycle::destroy_artifacts(state, &self.selected);
        for &id in &self.selected {
            crate::effects::kill_unit_id(state, id);
        }
        for i in 0..state.units.len() {
            if !state.units[i].is_avatar {
                state.units[i].tapped = true;
                if self.skip_untap && !state.unit_cannot_be_modified(&state.units[i]) {
                    state.units[i].skip_untap = true;
                }
            }
        }
        state.refresh_ongoing_effects();
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }

    pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
        state: &mut GameState,
        PromptReply { player: seat, action, registry, trace }: PromptReply<'_, TRACE, R>,
    ) -> Result<(), &'static str> {
        let slot = &mut state.spell_prompts.artifact_allocation;
        slot.as_mut()
            .ok_or("no artifact allocation pending")?
            .accept(seat, &action)
            .map_err(|_| "choose an available artifact for this minion")?;
        let mut selection = slot.take().unwrap().finish();
        match action {
            Action::ChooseUnit { unit_id } => selection.choosing_for = Some(unit_id),
            Action::ChooseArtifact {
                artifact_id: Some(id),
            } => selection.assign(selection.choosing_for.unwrap(), id),
            _ => unreachable!("accepted reply must belong to the active artifact selection"),
        }
        selection.advance::<TRACE, R>(state, registry, trace);
        Ok(())
    }
}
