//! Recipient replacements, before per-source damage prevention.

use crate::cards::CardId;
use crate::effects::{ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, PreparedStrike};
use crate::state::{GameState, PlayerId, Unit};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize, serde::Deserialize))]
pub enum DamageRedirect {
    Printed { unit_id: u16 },
    /// One use of a redirect granted by this caster. Each caster's
    /// available grants are consumed independently for each recipient.
    Granted { unit_id: u16, caster: PlayerId },
}

impl DamageRedirect {
    fn unit_id(self) -> u16 {
        match self {
            Self::Printed { unit_id } | Self::Granted { unit_id, .. } => unit_id,
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Hit {
    pub(crate) recipient: u16,
    pub(crate) amount: i16,
    pub(crate) redirected: bool,
    #[cfg_attr(
        feature = "ecs-replay",
        serde(skip_serializing_if = "std::ops::Not::not")
    )]
    pub(crate) draw_on_death: bool,
}

impl Hit {
    pub(crate) fn direct(recipient: u16, amount: i16) -> Self {
        Self {
            recipient,
            amount,
            redirected: false,
            draw_on_death: false,
        }
    }
}

#[derive(Clone, Copy)]
enum Range { Anywhere, Adjacent, Nearby }

#[derive(Clone, Copy)]
enum Recipient { Avatar, Ally, AvatarOrRoyalty }

#[derive(Clone, Copy)]
struct Rule {
    recipient: Recipient,
    range: Range,
    optional: bool,
    draw_on_death: bool,
}

impl Rule {
    fn required(recipient: Recipient, range: Range) -> Self {
        Self { recipient, range, optional: false, draw_on_death: false }
    }

    fn optional(recipient: Recipient, range: Range) -> Self {
        Self { optional: true, ..Self::required(recipient, range) }
    }

    fn draw_on_death(self) -> Self {
        Self { draw_on_death: true, ..self }
    }
}

#[path = "../generated/damage_redirect.rs"]
mod printed;

fn rule(unit: &Unit) -> Option<Rule> {
    if unit.silenced || unit.is_disabled() || unit.marked_for_death {
        return None;
    }
    printed::printed_redirection(unit.card)
}

fn printed_redirect(state: &GameState, source: &Unit, victim: &Unit) -> Option<Rule> {
    use crate::ecs::geometry::in_proximity;

    let allied = source.controller == victim.controller;
    let rule = rule(source)?;
    let eligible = match rule.recipient {
        Recipient::Avatar => allied && victim.is_avatar,
        Recipient::Ally => allied,
        Recipient::AvatarOrRoyalty => victim.is_avatar || printed::royalty(victim.card),
    };
    (eligible && match rule.range {
        Range::Anywhere => true,
        Range::Adjacent => in_proximity(state, source, victim, false),
        Range::Nearby => in_proximity(state, source, victim, true),
    }).then_some(rule)
}

fn faith_applies(state: &GameState, source: &Unit, victim: &Unit) -> bool {
    state.redirect_counts(source.id).is_some()
        && source.controller == victim.controller
        && crate::ecs::geometry::in_proximity(state, source, victim, true)
}

pub(crate) fn has_replacements(state: &GameState) -> bool {
    state.units.iter().any(|unit| {
        rule(unit).is_some()
            || (state.redirect_counts(unit.id).is_some() && !unit.is_disabled() && !unit.marked_for_death)
    })
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum After {
    Program(crate::ecs::program::ProgramFrame),
    Projectile {
        source: CardId,
        strike: Option<PreparedStrike>,
    },
    Combat(Box<crate::combat::PendingDamage>),
    Scripted {
        source: crate::damage::scripted::Source,
        after: crate::damage::scripted::Return,
    },
    /// Damage dealt at once, with no pause for a choice.
    Unanswered { strike: bool },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Redirect {
    after: After,
    hits: Vec<Hit>,
    cursor: usize,
    chooser: PlayerId,
    used: smallvec::SmallVec<[DamageRedirect; 4]>,
}

#[derive(Clone, Copy)]
struct Candidate {
    choice: DamageRedirect,
    optional: bool,
    draw_on_death: bool,
}

impl Redirect {
    pub(crate) fn scripted_return(&mut self) -> Option<&mut crate::damage::scripted::Return> {
        match &mut self.after {
            After::Scripted { after, .. } => Some(after),
            _ => None,
        }
    }

    pub(crate) fn start<const TRACE: bool, R: ScriptRegistry>(
        state: &mut GameState,
        hits: impl IntoIterator<Item = (u16, i16)>,
        after: After,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let hits = hits
            .into_iter()
            .map(|(recipient, amount)| Hit::direct(recipient, amount))
            .collect();
        Self {
            after,
            hits,
            cursor: 0,
            chooser: state.active_player,
            used: smallvec::SmallVec::new(),
        }
        .advance::<TRACE, R>(state, registry, trace);
    }

    pub(crate) fn player(&self) -> PlayerId {
        self.chooser
    }

    pub(crate) fn card(&self) -> Option<CardId> {
        match &self.after {
            After::Program(frame) => Some(frame.damage_source()),
            After::Projectile { source, .. } => Some(*source),
            After::Combat(_) | After::Unanswered { .. } => None,
            After::Scripted { source, after } => crate::damage::scripted::card(*source, after),
        }
    }

    fn candidates<'a>(&'a self, state: &'a GameState) -> impl Iterator<Item = Candidate> + 'a {
        let hit = self.hits[self.cursor];
        let victim = state
            .unit_index(hit.recipient)
            .map(|index| &state.units[index]);
        state.units.iter().flat_map(move |unit| {
            let Some(victim) = victim.filter(|victim| {
                hit.amount > 0
                    && unit.id != victim.id
                    && unit.controller == self.chooser
                    && !unit.is_disabled()
                    && !unit.marked_for_death
            }) else {
                return [None; 3].into_iter().flatten();
            };
            let printed = DamageRedirect::Printed { unit_id: unit.id };
            let mut choices = [None; 3];
            if !self.used.contains(&printed)
                && let Some(rule) = printed_redirect(state, unit, victim)
            {
                choices[0] = Some(Candidate {
                    choice: printed,
                    optional: rule.optional,
                    draw_on_death: rule.draw_on_death,
                });
            }
            if faith_applies(state, unit, victim) {
                for (caster, grants) in state
                    .redirect_counts(unit.id)
                    .unwrap_or_default()
                    .into_iter()
                    .enumerate()
                {
                    let choice = DamageRedirect::Granted {
                        unit_id: unit.id,
                        caster: caster as PlayerId,
                    };
                    let used = self.used.iter().filter(|&&prior| prior == choice).count();
                    if used < usize::from(grants) {
                        choices[1 + caster] = Some(Candidate {
                            choice,
                            optional: false,
                            draw_on_death: false,
                        });
                    }
                }
            }
            choices.into_iter().flatten()
        })
    }

    pub(crate) fn incoming(&self) -> (u16, i16) {
        let hit = self.hits[self.cursor];
        (hit.recipient, hit.amount)
    }

    pub(crate) fn actions(&self, state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
        if player != self.chooser {
            return;
        }
        let (from, _) = self.incoming();
        let mut mandatory = false;
        for candidate in self.candidates(state) {
            mandatory |= !candidate.optional;
            out.push(Action::ChooseDamageRedirect {
                from,
                choice: Some(candidate.choice),
            });
        }
        if !mandatory {
            out.push(Action::ChooseDamageRedirect { from, choice: None });
        }
    }

    fn select(&mut self, state: &GameState, candidate: Candidate) {
        self.used.push(candidate.choice);
        let strike = match &self.after {
            After::Combat(_) | After::Projectile { strike: Some(_), .. } | After::Unanswered { strike: true } => true,
            After::Scripted { source, .. } => source.is_strike(),
            After::Program(_) | After::Projectile { .. } | After::Unanswered { .. } => false,
        };
        let hit = &mut self.hits[self.cursor];
        if !hit.redirected && !strike {
            // Damage is raised before it's redirected (FAQ, Smoldering Hollow). A strike already was.
            let bonus = crate::catalog::site_modifiers::smoldering_hollow_bonus(state, hit.recipient);
            hit.amount = hit.amount.saturating_add(bonus);
        }
        hit.recipient = candidate.choice.unit_id();
        hit.redirected = true;
        hit.draw_on_death = candidate.draw_on_death;
    }

    fn next_hit(&mut self) {
        self.used.clear();
        self.cursor += 1;
    }

    fn advance<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        loop {
            if self.cursor == self.hits.len() {
                if self.chooser != state.active_player {
                    break;
                }
                self.chooser = 1 - self.chooser;
                self.cursor = 0;
            }
            if self.hits.is_empty() {
                break;
            }
            let (first, ambiguous) = {
                let mut candidates = self.candidates(state);
                (candidates.next(), candidates.next().is_some())
            };
            if ambiguous || first.is_some_and(|candidate| candidate.optional) {
                state.damage_redirect = Some(Box::new(self));
                return;
            }
            if let Some(candidate) = first {
                self.select(state, candidate);
            } else {
                self.next_hit();
            }
        }
        match self.after {
            After::Program(frame) => {
                frame.after_redirect::<TRACE, R>(state, &self.hits, registry, trace)
            }
            After::Projectile { source, strike } => crate::combat::projectile::after_redirect::<TRACE, R>(
                state, source, strike, &self.hits, registry, trace,
            ),
            After::Scripted { source, after } => crate::damage::scripted::resolve::<TRACE, R>(
                state, source, after, self.hits, registry, trace,
            ),
            After::Unanswered { .. } => unreachable!("applied at once"),
            After::Combat(combat) => {
                combat.after_redirect::<TRACE, R>(state, &self.hits, registry, trace)
            }
        }
    }

    pub(crate) fn cancel(self, state: &mut GameState) {
        match self.after {
            After::Program(frame) => frame.finish(state),
            After::Scripted { after, .. } => after.cancel(state),
            After::Projectile { .. } | After::Combat(_) | After::Unanswered { .. } => {}
        }
    }
}

/// Apply required redirects for damage that can't wait for a choice. When several
/// apply, the first is used. Optional ones aren't offered here.
pub(crate) fn redirect_now(state: &GameState, hits: impl IntoIterator<Item = (u16, i16)>, strike: bool) -> Vec<Hit> {
    let mut redirect = Redirect {
        after: After::Unanswered { strike },
        hits: hits.into_iter().map(|(recipient, amount)| Hit::direct(recipient, amount)).collect(),
        cursor: 0,
        chooser: state.active_player,
        used: smallvec::SmallVec::new(),
    };
    if !has_replacements(state) {
        return redirect.hits;
    }
    for chooser in [state.active_player, 1 - state.active_player] {
        redirect.chooser = chooser;
        redirect.cursor = 0;
        while redirect.cursor < redirect.hits.len() {
            let required = redirect.candidates(state).find(|candidate| !candidate.optional);
            match required {
                Some(candidate) => redirect.select(state, candidate),
                None => redirect.next_hit(),
            }
        }
    }
    redirect.hits
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let pending = state
        .damage_redirect
        .as_ref()
        .expect("pending damage redirect");
    let Action::ChooseDamageRedirect { from, choice } = action else {
        return Err("choose a damage redirection effect");
    };
    if pending.chooser != player || pending.hits[pending.cursor].recipient != from {
        return Err("illegal damage redirect");
    }
    let selected = if let Some(choice) = choice {
        Some(
            pending
                .candidates(state)
                .find(|candidate| candidate.choice == choice)
                .ok_or("illegal damage redirect")?,
        )
    } else {
        if pending
            .candidates(state)
            .any(|candidate| !candidate.optional)
        {
            return Err("mandatory damage redirect");
        }
        None
    };
    let mut pending = state.damage_redirect.take().unwrap();
    let projectile = matches!(pending.after, After::Projectile { .. });
    if let Some(candidate) = selected {
        pending.select(state, candidate);
    } else {
        pending.next_hit();
    }
    pending.advance::<TRACE, R>(state, registry, trace);
    if projectile && state.damage_redirect.is_none() && state.death_flow.is_none() {
        crate::combat::projectile::resume::<TRACE, R>(state, registry, trace);
    }
    Ok(())
}
