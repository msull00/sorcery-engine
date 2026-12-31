//! Checked host API using the engine's built-in registry.
//!
//! Keep one [Session] per match. For each [Session::pending_players] entry,
//! retain the [Decision] on the host. Bind the request ID to that decision and
//! authenticate the responding viewer before calling [Session::submit].
//! A successful reply invalidates every outstanding decision for that match.
//!
//! With `ecs-replay`, serializing a decision sends its viewer-specific fields
//! and skips host-only mappings. Never send a session log or [GameState].
//!
//! # Example
//!
//! ```
//! use sorcery_engine::session::*;
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let deck = DeckSpec::new("Magician")?.spellbook(60, "Grey Wolves")?;
//! let mut game = Session::new(GameConfig::new([deck.clone(), deck]).seed(17))?;
//!
//! // Local callers name an action.
//! game.play(Player::P0, Action::KeepHand)?;
//!
//! // Hosts issue a decision and submit the client's index against it.
//! let request = game.decision(Player::P1).unwrap();
//! let keep = request.observation().visible_choices.iter()
//!     .position(|a| *a == Action::KeepHand).unwrap();
//! game.submit(Player::P1, &request, Choice::Visible(keep))?;
//! assert_eq!(game.last_events(Viewer::spectator()).len(), 1);
//! # Ok(()) }
//! ```
#![deny(missing_docs)]

pub use crate::cards::{CardId, UnknownCardName, card_by_name};
pub use crate::deck::{DeckEntry, DeckViolation, DeckZone, validate_entries};
pub use crate::ecs::observation::{StolenCast, StolenCastChoice};
pub use crate::ecs::{
    observation::Observation,
    world::{OutOfBounds, Player},
};
pub use crate::engine::{Action, DeckChoice, DeckSpec};
pub use crate::movement::MovePath;
pub use crate::state::{GameFormat, GameState, Phase, TournamentRules};

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize, serde::Deserialize))]
/// Ordered input for one deterministic deal. Keep private.
pub struct GameConfig {
    /// Decks indexed by seat. The engine shuffles the supplied pile order.
    pub decks: [DeckSpec; 2],
    /// Public rules references selected at registration, outside the piles.
    /// Supply a Unique Dragon for Dragonlord and None for other avatars.
    #[cfg_attr(feature = "ecs-replay", serde(default, skip_serializing_if = "no_references"))]
    pub references: [Option<CardId>; 2],
    /// Initial random stream seed, including zero.
    pub seed: u32,
    /// Starting seat, either 0 or 1.
    pub first_player: u8,
    /// Rules format retained by the game and checked by the simulator.
    pub format: GameFormat,
}

#[derive(Debug, PartialEq, Eq)]
/// A deal rejected before the opening state was created.
pub enum SetupError {
    /// The supplied first player was outside 0..=1.
    InvalidSeat(u8),
    /// Registration failed before any game state was created.
    IllegalDeck {
        /// Zero-based owner of the rejected list.
        seat: u8,
        /// All registration errors for this seat.
        violations: Vec<DeckViolation>,
    },
    /// A public reference or study deck failed structural validation.
    InvalidDeck {
        /// Zero-based owner of the rejected deck.
        seat: u8,
        /// The first failed structural check.
        reason: &'static str,
    },
}

impl std::fmt::Display for SetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSeat(id) => write!(f, "invalid first seat {id}"),
            Self::IllegalDeck { seat, violations } => {
                write!(f, "seat {seat} has an illegal deck")?;
                for issue in violations {
                    write!(f, " ({issue})")?;
                }
                Ok(())
            }
            Self::InvalidDeck { seat, reason } => {
                write!(f, "seat {seat} has an invalid deck ({reason})")
            }
        }
    }
}
impl std::error::Error for SetupError {}

#[cfg(feature = "ecs-replay")]
fn no_references(cards: &[Option<CardId>; 2]) -> bool {
    cards.iter().all(Option::is_none)
}

impl GameConfig {
    fn validate_reference(&self, seat: usize) -> Result<(), SetupError> {
        crate::deck::DeckRules::validate_reference(self.decks[seat].avatar, self.references[seat])
            .map_err(|reason| SetupError::InvalidDeck { seat: seat as u8, reason })
    }

    /// Check the seat and both registrations without shuffling or consuming the configuration.
    pub fn validate(&self) -> Result<(), SetupError> {
        Player::try_from(self.first_player)
            .map_err(|_| SetupError::InvalidSeat(self.first_player))?;
        for (seat, deck) in self.decks.iter().enumerate() {
            deck.validate(self.format)
                .map_err(|violations| SetupError::IllegalDeck {
                    seat: seat as u8,
                    violations,
                })?;
            self.validate_reference(seat)?;
        }
        Ok(())
    }

    /// Enforce registration before spawning or drawing.
    pub fn deal(self) -> Result<GameState, SetupError> {
        self.deal_with_rules(TournamentRules::default())
    }

    /// Deal a registered game with the selected optional event rules.
    pub fn deal_with_rules(self, rules: TournamentRules) -> Result<GameState, SetupError> {
        self.validate()?;
        let mut state = self.spawn();
        state.tournament = rules;
        Ok(state)
    }

    /// Allow partial piles and excess copies in trusted fixtures. Still checks
    /// catalogue IDs, tokens, avatar type, pre-game marks and the starting seat.
    pub fn deal_for_study(self) -> Result<GameState, SetupError> {
        Player::try_from(self.first_player)
            .map_err(|_| SetupError::InvalidSeat(self.first_player))?;
        for (seat, deck) in self.decks.iter().enumerate() {
            let invalid = |reason| SetupError::InvalidDeck {
                seat: seat as u8,
                reason,
            };
            deck.validate_setup().map_err(invalid)?;
            if deck.avatar.def().card_type != crate::cards::CardType::Avatar {
                return Err(invalid("expected an avatar"));
            }
            self.validate_reference(seat)?;
        }
        Ok(self.spawn())
    }

    fn spawn(self) -> GameState {
        let mut state = crate::engine::create_game_in_format(
            self.decks, self.seed, self.first_player, self.format,
        );
        if self.references.iter().any(Option::is_some) {
            state.borrowed_abilities.set_aside = self.references;
        }
        state
    }
}

use crate::ecs::observation::observe_for_policy;
use std::sync::Arc;
mod events;
mod offers;
mod setup;
pub use events::{
    EndReason, EntityChange, EntityRef, Event, EventKind, Placement, ValueKind, ValueTarget,
    Viewer, Zone,
};
use offers::Reply;
pub use offers::{CargoMenu, ChoiceSource, ProjectionError, SpecialChoice};

/// One writer per match. Keep this object on the trusted host.
pub struct Session {
    #[cfg(feature = "ecs-replay")]
    log: Option<Replay>,
    state: GameState,
    scratch: Option<Box<GameState>>,
    atlas: Option<u16>,
    events: Vec<events::RawEvent>,
    identity: Arc<()>,
    revision: u64,
}

/// Trusted host record of one accepted reply. The choice and action can reveal
/// private information. Only the events are projected for public spectators.
#[derive(Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub struct Receipt {
    /// Revision after applying the reply.
    pub revision: u64,
    /// Player who made the decision.
    pub viewer: Player,
    /// Player whose resources were used.
    pub seat: Player,
    /// Index or selection in the issued decision.
    pub choice: Choice,
    /// Resolved action, absent for a commitment.
    pub action: Option<Action>,
    /// Public effects in engine emission order, possibly empty.
    pub events: Vec<Event>,
}

/// Retain on the server. Send the projected fields only to the authenticated viewer.
/// Bind the client's response to this exact decision, even across reconnects.
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub struct Decision {
    #[cfg_attr(feature = "ecs-replay", serde(skip))]
    identity: Arc<()>,
    revision: u64,
    view: Observation,
    special: Vec<SpecialChoice>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    cargo: Vec<CargoMenu>,
    #[cfg_attr(feature = "ecs-replay", serde(skip))]
    replies: Vec<Reply>,
    #[cfg_attr(feature = "ecs-replay", serde(skip))]
    stolen: Box<[Action]>,
    seat: Player,
}

/// Shows public facts only. Hands, piles, commitments and the event log are omitted.
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("revision", &self.revision)
            .field("turn", &self.state.turn)
            .field("phase", &self.state.phase)
            .field("active_player", &self.state.active_player)
            .field("winner", &self.state.winner)
            .field("pending_players", &self.pending_players().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

/// Omits the choices and private reply mapping, which reveal the viewer's hand.
/// Read [Decision::observation] to inspect them.
impl std::fmt::Debug for Decision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decision")
            .field("revision", &self.revision)
            .field("viewer", &self.view.viewer)
            .field("seat", &self.seat)
            .finish_non_exhaustive()
    }
}

impl Decision {
    /// Seat-visible facts, ordinary actions and stolen spell choices.
    pub fn observation(&self) -> &Observation {
        &self.view
    }
    /// Accepted reply count, including opening decisions and atlas commitments.
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// Seat whose resources are used, which can differ from the viewer.
    pub fn seat(&self) -> Player {
        self.seat
    }
    /// Additional choices for which the host owns a private reply mapping.
    pub fn special_choices(&self) -> &[SpecialChoice] {
        &self.special
    }
    /// Selectable loads when the exhaustive cargo list would exceed 65,535 entries.
    pub fn cargo_groups(&self) -> &[CargoMenu] {
        &self.cargo
    }

    /// True when at least one response is available. This does not certify completeness.
    pub fn has_choices(&self) -> bool {
        !self.cargo.is_empty() || !self.special.is_empty()
            || !self.view.visible_choices.is_empty()
            || !self.view.stolen_choices.is_empty()
    }
}

/// Index into the corresponding list in the issued observation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize, serde::Deserialize))]
pub enum Choice {
    /// Index into [Observation::visible_choices].
    Visible(usize),
    /// Index into [Observation::stolen_choices].
    Stolen(usize),
    /// Index into [Decision::special_choices].
    Special(usize),
    /// An alternate voluntary path or a full prefix of a longer route.
    /// Use [Session::route_extensions] to build it before submitting.
    Route {
        /// Index of a visible movement option or the current route's FinishSelection.
        visible: usize,
        /// Complete route, a prefix of [MovePath::CAPACITY] steps, or additional steps.
        path: MovePath,
    },
    /// Subset of a compact cargo menu. Prefer [Decision::cargo_choice].
    /// Bits index public artifact IDs followed by public passenger IDs.
    Cargo {
        /// Index into [Decision::cargo_groups].
        group: usize,
        /// Bitset over the concatenated public lists. Serialized as a decimal
        /// string above 2^53 - 1, where JavaScript numbers lose precision.
        #[cfg_attr(feature = "ecs-replay", serde(with = "crate::ecs::snapshot::json_u64"))]
        selected: u64,
    },
}

#[derive(Debug, PartialEq, Eq)]
/// A refused submission. The current game and revision are unchanged.
pub enum SubmitError {
    /// The authenticated viewer differs from the recipient.
    WrongViewer,
    /// The request belongs to a different session or an earlier revision.
    Stale,
    /// The index is outside the selected list.
    InvalidChoice,
    /// The engine refused resolution. Treat the diagnostic as host-only.
    Rejected(crate::game::ActionError),
    /// The session has exhausted the space of revision identifiers.
    RevisionExhausted,
}

impl std::fmt::Display for SubmitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongViewer => f.write_str("the decision was issued to the other player"),
            Self::Stale => f.write_str("the decision is out of date or belongs to another session"),
            Self::InvalidChoice => f.write_str("the choice is not available"),
            Self::Rejected(error) => write!(f, "the engine rejected the action ({error})"),
            Self::RevisionExhausted => f.write_str("the session has no revision numbers left"),
        }
    }
}
impl std::error::Error for SubmitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Rejected(error) => Some(error),
            _ => None,
        }
    }
}

/// A refused [Session::play]. The current game and revision are unchanged.
#[derive(Debug, PartialEq, Eq)]
pub enum PlayError {
    /// This player has nothing to decide now. The other player may be deciding,
    /// or the game may be over. See [Session::pending_players].
    NotDeciding(Player),
    /// The player has a decision, but its visible choices do not include this action.
    NotOffered(Action),
    /// The session refused the offered action.
    Refused(SubmitError),
}

impl std::fmt::Display for PlayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotDeciding(player) => write!(f, "player {} has no decision to make", u8::from(*player)),
            Self::NotOffered(action) => write!(f, "{action:?} is not among the visible choices"),
            Self::Refused(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for PlayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Refused(error) => error.source(),
            _ => None,
        }
    }
}

impl Session {
    /// Check setup and deal a match without recording a recovery log.
    pub fn new(config: GameConfig) -> Result<Self, SetupError> {
        Self::new_with_rules(config, TournamentRules::default())
    }

    /// Start an unrecorded match with the selected optional event rules.
    pub fn new_with_rules(config: GameConfig, rules: TournamentRules) -> Result<Self, SetupError> {
        Ok(Self::from_deal(config.deal_with_rules(rules)?))
    }

    /// Trusted partial-deck fixture, without registration checks or recovery recording.
    pub fn for_study(config: GameConfig) -> Result<Self, SetupError> {
        Ok(Self::from_deal(config.deal_for_study()?))
    }

    /// Start a fresh, unrecorded study from a trusted engine position.
    /// The caller owns setup validation. This cannot restore session-only
    /// commitments, request identity or replay history. Use Replay for recovery.
    pub fn from_study_state(state: GameState) -> Self {
        Self::from_deal(state)
    }

    fn from_deal(state: GameState) -> Self {
        Self {
            state,
            scratch: None,
            atlas: None,
            events: Vec::new(),
            #[cfg(feature = "ecs-replay")]
            log: None,
            identity: Arc::new(()),
            revision: 0,
        }
    }
    /// Privileged, including both hands and unread piles.
    pub fn state(&self) -> &GameState {
        &self.state
    }
    /// Accepted reply count, including opening decisions and atlas commitments.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Events emitted after `since_revision`, redacted for `viewer`.
    /// Passing `0` returns all events from revision `1` onward.
    pub fn events_since(&self, viewer: impl Into<Viewer>, since_revision: u64) -> Vec<Event> {
        let viewer = viewer.into();
        let start = self
            .events
            .partition_point(|event| event.revision <= since_revision);
        self.events[start..]
            .iter()
            .map(|event| event.project(viewer))
            .collect()
    }

    /// Events emitted by the most recent accepted revision, redacted for `viewer`.
    pub fn last_events(&self, viewer: impl Into<Viewer>) -> Vec<Event> {
        if self.revision == 0 {
            return Vec::new();
        }
        self.events_since(viewer, self.revision - 1)
    }

    /// Eligible viewers in seat order. Two may decide during opening and none after game over.
    pub fn pending_players(&self) -> impl Iterator<Item = Player> + '_ {
        self.state.pending_decisions().map(|d| Player::try_from(d.player()).unwrap())
    }

    /// Read seat-visible facts. Use [Self::decision] for all response lists.
    pub fn observe(&self, viewer: Player) -> Observation {
        self.decision(viewer)
            .map(|d| d.view)
            .unwrap_or_else(|| observe_for_policy(&self.state, viewer, &*crate::RULES))
    }

    /// Read public-only board facts for a spectator, with all private hands,
    /// peeks and choices redacted.
    pub fn observe_spectator(&self) -> Observation {
        let mut view = observe_for_policy(&self.state, Player::try_from(0).unwrap(), &*crate::RULES);
        let public = crate::ecs::observation::public_hands(&self.state);
        for (seat, (faces, _)) in view.players.iter_mut().zip(public) {
            seat.revealed_hand = faces.to_vec();
        }
        view.controlled = None;
        view.hand.clear();
        view.collection.clear();
        view.stolen_spells.clear();
        view.private_spells.clear();
        view.visible_choices.clear();
        view.choice_purpose = None;
        view.magic_copies = None;
        view.stolen_choices.clear();
        view.projectile = None;
        view.damage_redirect = None;
        view.random = None;
        view.known_atlas = None;
        view.known_spellbook = None;
        view.looked_deck = None;
        view.choosing_sleeper = false;
        view
    }

    /// Issue a request for an eligible viewer, or return None for a waiting seat.
    pub fn decision(&self, viewer: Player) -> Option<Decision> {
        let decision = self.state.pending_decisions().find(|d| d.player() == u8::from(viewer))?;
        Some(self.project_decision(viewer, decision.seat().try_into().unwrap()))
    }

    /// The host authenticates the viewer. A successful reply expires all decisions
    /// including the other player's opening offer. Refusals preserve the revision.
    pub fn submit(
        &mut self,
        viewer: Player,
        decision: &Decision,
        choice: Choice,
    ) -> Result<(), SubmitError> {
        self.apply_choice(viewer, decision, choice).map(|_| ())
    }

    /// Submit an action from this player's current visible choices, then return
    /// the resulting events as that player sees them. The list can be empty.
    ///
    /// Use this in local games, tests and bots, where the caller picks the action
    /// from the current position. A host with remote players must keep using
    /// [Self::decision] and [Self::submit]. They refuse a reply to an expired
    /// decision, but this method applies it to the current one if the same action
    /// is still offered.
    ///
    /// Stolen spells, cargo, atlas commitments and custom routes are not visible
    /// choices. Submit them with [Self::submit].
    pub fn play(&mut self, player: Player, action: Action) -> Result<Vec<Event>, PlayError> {
        let decision = self.decision(player).ok_or(PlayError::NotDeciding(player))?;
        let index = decision.view.visible_choices.iter().position(|offered| *offered == action)
            .ok_or(PlayError::NotOffered(action))?;
        self.submit(player, &decision, Choice::Visible(index)).map_err(PlayError::Refused)?;
        Ok(self.last_events(player))
    }

    fn validate_request(&self, viewer: Player, decision: &Decision) -> Result<(), SubmitError> {
        if self.revision != decision.revision || !Arc::ptr_eq(&decision.identity, &self.identity) {
            return Err(SubmitError::Stale);
        }
        if viewer != decision.view.viewer {
            return Err(SubmitError::WrongViewer);
        }
        Ok(())
    }

    fn route_window_open(&self) -> bool {
        use crate::ecs::interrupt::Window;
        !self.state.has_pending_response()
            || (Window::pending(&self.state) == Some(Window::Combat)
                && self.state.battle.as_ref().is_some_and(|battle| battle.choosing_defense_route()))
    }

    /// Query the next steps of a voluntary move or defense without changing the decision.
    /// Start with an empty path. Submit a full prefix at [MovePath::CAPACITY].
    /// If further steps are legal, use the next decision's visible ChooseStep
    /// and FinishSelection actions. Defenders must finish at the attack.
    pub fn route_extensions(
        &self, viewer: Player, decision: &Decision, unit_id: u16, prefix: MovePath,
    ) -> Result<Vec<MovePath>, SubmitError> {
        self.validate_request(viewer, decision)?;
        if !self.route_window_open() || !decision.view.visible_choices.iter().any(|action| {
            matches!(action, Action::MoveUnit { unit_id: id, .. } if *id == unit_id)
                || matches!(action, Action::MoveByPath { unit_id: id, path, attack: None } if *id == unit_id && !path.is_empty())
        }) {
            return Err(SubmitError::InvalidChoice);
        }
        Ok(self.state.route_extensions(unit_id, prefix))
    }

    fn apply_choice(
        &mut self,
        viewer: Player,
        decision: &Decision,
        choice: Choice,
    ) -> Result<Option<Action>, SubmitError> {
        self.validate_request(viewer, decision)?;
        let revision = self
            .revision
            .checked_add(1)
            .ok_or(SubmitError::RevisionExhausted)?;
        let reply = match choice {
            Choice::Visible(i) => decision
                .view
                .visible_choices
                .get(i)
                .copied()
                .map(Reply::Apply),
            Choice::Stolen(i) => decision.stolen.get(i).copied().map(Reply::Apply),
            Choice::Special(i) => decision.replies.get(i).copied(),
            Choice::Route { visible, path } => {
                if !self.route_window_open()
                    && self.state.route_declaration.as_ref().and_then(|r| r.explicit_unit()).is_none()
                {
                    return Err(SubmitError::InvalidChoice);
                }
                decision.route_action(visible, path).map(Reply::Apply)
            }
            Choice::Cargo { group, selected } => decision.cargo.get(group)
                .and_then(|menu| menu.resolve(&self.state, viewer, selected))
                .map(Reply::Apply),
        }
        .ok_or(SubmitError::InvalidChoice)?;
        let applied = match reply {
            Reply::Commit(source) => {
                if offers::commit_reveals_atlas(&self.state, source) {
                    let seat = usize::from(u8::from(decision.seat));
                    self.state.players[seat].reveal_atlas_top();
                }
                self.atlas = Some(source);
                None
            }
            Reply::Apply(action) => {
                // A rejected action must preserve the commitment and the game.
                let mut next = match self.scratch.take() {
                    Some(mut buf) => {
                        (*buf).clone_from(&self.state);
                        buf
                    }
                    None => Box::new(self.state.clone()),
                };
                if let Err(err) = next.apply(viewer.into(), action) {
                    self.scratch = Some(next);
                    return Err(SubmitError::Rejected(err));
                }
                // An unmatched prefix is an invitation to declare more steps.
                // It must never commit movement to an unoffered endpoint.
                if let Choice::Route { visible, path } = choice
                    && next.route_declaration.is_none()
                    && decision.route_option(visible).is_some_and(|(_, dest)| dest != path.destination())
                {
                    self.scratch = Some(next);
                    return Err(SubmitError::InvalidChoice);
                }
                events::diff_states(revision, &self.state, &next, Some(action), &mut self.events);
                std::mem::swap(&mut self.state, &mut *next);
                self.scratch = Some(next);
                self.atlas = None;
                Some(action)
            }
        };
        #[cfg(feature = "ecs-replay")]
        if let Some(log) = &mut self.log {
            log.steps.push(replay::Step {
                revision: decision.revision(),
                viewer: viewer.into(),
                choice,
            });
        }
        self.revision = revision;
        Ok(applied)
    }

    /// Independent analysis position, retaining the revision and outstanding
    /// commitment. Request fresh decisions on the fork. History is not copied.
    pub fn fork_for_study(&self) -> Self {
        let mut fork = Self::from_deal(self.state.clone());
        fork.atlas = self.atlas;
        fork.revision = self.revision;
        fork
    }

    /// Apply a reply and collect its host-only receipt. To preview a choice
    /// without committing it, use this on a [Self::fork_for_study] position.
    pub fn submit_with_receipt(
        &mut self,
        viewer: Player,
        decision: &Decision,
        choice: Choice,
    ) -> Result<Receipt, SubmitError> {
        let action = self.apply_choice(viewer, decision, choice)?;
        Ok(Receipt {
            revision: self.revision,
            viewer,
            seat: decision.seat(),
            choice,
            action,
            events: self.last_events(Viewer::spectator()),
        })
    }

    /// Concede the match for `seat`, awarding victory to the opponent and
    /// emitting an [EventKind::Outcome] with [EndReason::Concede].
    /// A recorded session keeps the concession in its recovery log.
    pub fn concede(&mut self, seat: Player) -> Result<(), SubmitError> {
        if self.state.winner.is_some() || self.state.phase == Phase::Over {
            return Err(SubmitError::InvalidChoice);
        }
        let revision = self
            .revision
            .checked_add(1)
            .ok_or(SubmitError::RevisionExhausted)?;
        let winner_id = 1 - u8::from(seat);
        let winner = Player::try_from(winner_id).expect("valid seat");
        self.state.winner = Some(winner_id);
        self.state.phase = Phase::Over;
        self.atlas = None;
        self.events.push(events::RawEvent {
            revision,
            kind: EventKind::Outcome {
                winner: Some(winner),
                reason: EndReason::Concede,
            },
        });
        #[cfg(feature = "ecs-replay")]
        if let Some(log) = &mut self.log {
            log.concede(self.revision, seat);
        }
        self.revision = revision;
        Ok(())
    }
}

#[cfg(feature = "ecs-replay")]
mod replay;
#[cfg(feature = "ecs-replay")]
pub use replay::{Replay, ReplayError};

#[cfg(test)]
#[test]
fn controlled_and_terminal_decisions_follow_the_chooser() {
    let deck = DeckSpec {
        avatar: card_by_name("Sorcerer").unwrap(),
        atlas: vec![card_by_name("Valley").unwrap(); 10],
        spellbook: vec![card_by_name("Bosk Troll").unwrap(); 10],
        collection: vec![],
    };
    let mut game = Session::for_study(GameConfig {
        references: [None; 2],
        decks: [deck.clone(), deck],
        seed: 17,
        first_player: 0,
        format: GameFormat::Constructed,
    })
    .unwrap();
    for p in 0..2 {
        game.state.apply(p, Action::KeepHand).unwrap();
    }
    let first = game.state.actions(0)[0];
    game.state.apply(0, first).unwrap();
    game.state.turn_controlled = true;
    let actor = Player::try_from(0).unwrap();
    let controller = Player::try_from(1).unwrap();
    let local = game.state.pending_decisions().next().unwrap();
    assert_eq!((local.player(), local.seat()), (1, 0));
    assert_eq!(local.actions(), game.state.actions(1));
    assert!(game.decision(actor).is_none());
    let decision = game.decision(controller).unwrap();
    assert_eq!(decision.seat(), actor);
    assert!(decision.observation().controlled.is_some());
    assert!(game.observe(actor).controlled.is_none());
    assert_eq!(
        game.submit(actor, &decision, Choice::Visible(0)),
        Err(SubmitError::WrongViewer)
    );
    game.submit(controller, &decision, Choice::Visible(0))
        .unwrap();
    game.state.phase = Phase::Over;
    assert_eq!(game.pending_players().count(), 0);
    assert_eq!(game.state.pending_decisions().count(), 0);
}

#[cfg(test)]
mod tests;
