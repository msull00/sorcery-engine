use crate::cards::CardId;
use crate::ecs::draw_frames::{Choice, DrawFrames};
use crate::ecs::frame::FrameId;
use crate::effects::{HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, DeckChoice, check_state_based_with};
use crate::state::{GameState, Phase, PlayerId};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Stage {
    Declare { count: u8 },
    Draw { sites: u8, spells: u8 },
    Complete,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Completion {
    SkipTurn,
    AddArtifactLevel { id: u16 },
    TeleportArtifact { id: u16 },
    ResolveSpell { owner: PlayerId },
    Resume,
    GrantMovement { unit_id: u16, steps: i8 },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Continuation {
    MoveAttack(Box<crate::engine::MoveAttack>),
    WaveOfEviction(crate::catalog::wave_of_eviction::Wave),
    Avalanche(crate::catalog::avalanche::Sweep),
    Defense(Box<crate::combat::Defense>),
    Combat(Box<crate::combat::Continuation>),
    Blink,
    TeleportSpell(crate::unit_magic::FinalZone),
}

impl Continuation {
    pub(crate) fn finish_canceled(&self, state: &mut GameState) {
        match self {
            Self::Combat(combat) => combat.finish_canceled(state),
            Self::TeleportSpell(zone) => zone.transfer(state),
            _ => {}
        }
    }

    pub(crate) fn suspended_combat_frame(&self) -> Option<crate::ecs::frame::FrameId> {
        match self {
            Self::Defense(defense) => Some(defense.suspended_frame()),
            Self::Combat(combat) => combat.suspended_draw_frame(),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
enum Progress {
    Queued(Stage),
    Active(Box<DrawFrames>),
}

#[derive(Clone, Debug)]
pub(crate) struct DeclaredDraw {
    pub(crate) player: PlayerId,
    pub(crate) source: CardId,
    progress: Progress,
    completion: Completion,
}

pub(crate) fn start(
    state: &mut GameState,
    player: PlayerId,
    source: CardId,
    count: u8,
    completion: Completion,
) {
    start_with_frame(state, player, source, count, completion, None);
}

pub(crate) fn start_with_frame(
    state: &mut GameState,
    player: PlayerId,
    source: CardId,
    count: u8,
    completion: Completion,
    frame: Option<FrameId>,
) {
    let stage = Stage::Declare { count };
    let progress = match frame {
        Some(root) => Progress::Active(Box::new(DrawFrames::reuse_root(state.frame_ids, root, stage))),
        None => Progress::Queued(stage),
    };
    let draw = DeclaredDraw {
        player,
        source,
        progress,
        completion,
    };
    if state.declared_draw.is_some() {
        state.declared_draw_queue.push(draw);
    } else {
        activate(state, draw, None);
    }
}

fn activate(state: &mut GameState, mut draw: DeclaredDraw, caller: Option<Continuation>) {
    if let Progress::Queued(stage) = draw.progress {
        draw.progress = Progress::Active(Box::new(DrawFrames::new(state.frame_ids, stage)));
    }
    if let Some(continuation) = caller {
        draw.suspend(continuation);
    }
    state.declared_draw = Some(draw);
    ask(state);
}

fn ask(state: &mut GameState) {
    let ids = state.frame_ids;
    let player = state.declared_draw.as_ref().expect("active declared draw").player;
    let no_atlas = state.has_no_atlas(player);
    let draw = state.declared_draw.as_mut().expect("active declared draw");
    let frames = draw.active_frames();
    frames.ask(ids, player, frames.stage().choices(no_atlas));
    state.frame_ids = frames.ids();
}

impl Stage {
    fn choices(self, no_atlas: bool) -> impl Iterator<Item = Choice> {
        let (split, sites, spells) = match self {
            Self::Declare { count } => (Some(0..=if no_atlas { 0 } else { count }), false, false),
            Self::Draw { sites, spells } => (None, sites > 0, spells > 0),
            Self::Complete => (None, false, false),
        };
        split
            .into_iter()
            .flatten()
            .map(Choice::Split)
            .chain(sites.then_some(Choice::Take(DeckChoice::Atlas)))
            .chain(spells.then_some(Choice::Take(DeckChoice::Spellbook)))
    }
}

#[cfg(feature = "ecs-replay")]
impl serde::Serialize for DeclaredDraw {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;

        let archive = self.frames();
        let mut record =
            serializer.serialize_struct("DeclaredDraw", 5 + usize::from(archive.is_some()))?;
        record.serialize_field("player", &self.player)?;
        record.serialize_field("source", &self.source)?;
        record.serialize_field("stage", &self.stage())?;
        if let Some(frames) = archive {
            record.serialize_field("frames", frames)?;
        }
        record.serialize_field("completion", &self.completion)?;
        record.serialize_field("continuation", &self.caller())?;
        record.end()
    }
}

impl DeclaredDraw {
    pub(crate) fn caller(&self) -> Option<&Continuation> {
        self.frames().and_then(DrawFrames::caller)
    }

    fn stage(&self) -> Stage {
        match &self.progress {
            Progress::Queued(stage) => *stage,
            Progress::Active(frames) => frames.stage(),
        }
    }

    fn frames(&self) -> Option<&DrawFrames> {
        match &self.progress {
            Progress::Queued(_) => None,
            Progress::Active(frames) => Some(frames),
        }
    }

    fn frames_mut(&mut self) -> Option<&mut DrawFrames> {
        match &mut self.progress {
            Progress::Queued(_) => None,
            Progress::Active(frames) => Some(frames),
        }
    }

    fn active_frames(&mut self) -> &mut DrawFrames {
        self.frames_mut().expect("active declared draw")
    }

    pub(crate) fn suspend(&mut self, continuation: Continuation) {
        self.active_frames().suspend(continuation);
    }

    pub(crate) fn chooser(&self) -> PlayerId {
        self.frames()
            .and_then(DrawFrames::chooser)
            .unwrap_or(self.player)
    }

    pub(crate) fn actions(&self, player: PlayerId, out: &mut Vec<Action>) {
        if let Some(frames) = self.frames() {
            out.extend(frames.offers(player).iter().copied().map(Choice::action));
        }
    }

    pub(crate) fn source_for(&self, seat: PlayerId, reply: Action) -> Option<CardId> {
        let choice = match reply {
            Action::DeclareDrawSplit { sites } => Choice::Split(sites),
            Action::DrawChoice { deck } => Choice::Take(deck),
            _ => return None,
        };
        self.frames()?.offers(seat).contains(&choice).then_some(self.source)
    }

    pub(crate) fn chains_draw_mut(&mut self) -> Option<&mut crate::resolution::draw::DrawFlow> {
        self.frames_mut()?.chains_draw_mut()
    }
}

pub(crate) fn open_chains(state: &mut GameState, candidates: &[u16]) -> bool {
    let ids = state.frame_ids;
    let Some(frames) = state
        .declared_draw
        .as_mut()
        .and_then(DeclaredDraw::frames_mut)
    else {
        return false;
    };
    if !frames.resolving_card {
        return false;
    }
    frames.open_chains(ids, state.active_player, candidates);
    state.frame_ids = frames.ids();
    true
}

pub(crate) fn chains_player(state: &GameState) -> Option<PlayerId> {
    let frames = state.declared_draw.as_ref()?.frames()?;
    frames.chains_draw()?;
    frames.chooser()
}

pub(crate) fn chains_actions(state: &GameState, player: PlayerId, out: &mut Vec<Action>) -> bool {
    let Some(choices) = chains_choices(state, player) else {
        return false;
    };
    out.extend(choices.iter().copied().map(Choice::action));
    true
}

pub(crate) fn chains_draw(state: &GameState) -> Option<&crate::resolution::draw::DrawFlow> {
    state.declared_draw.as_ref()?.frames()?.chains_draw()
}

pub(crate) fn chains_choices(state: &GameState, player: PlayerId) -> Option<&[Choice]> {
    let frames = state.declared_draw.as_ref()?.frames()?;
    frames.chains_draw()?;
    Some(frames.offers(player))
}

pub(crate) fn park_chains(state: &mut GameState, draw: crate::resolution::draw::DrawFlow) {
    state
        .declared_draw
        .as_mut()
        .and_then(DeclaredDraw::frames_mut)
        .expect("active framed draw")
        .park_chains(draw);
}

pub(crate) fn take_chains(
    state: &mut GameState,
    player: PlayerId,
    unit_id: u16,
) -> Result<crate::resolution::draw::DrawFlow, &'static str> {
    state
        .declared_draw
        .as_mut()
        .and_then(DeclaredDraw::frames_mut)
        .expect("active framed draw")
        .take_chains(player, unit_id)
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let draw = state.declared_draw.as_mut().expect("declared draw pending");
    if player != draw.player {
        return Err("waiting for drawing player");
    }
    match (draw.stage(), action) {
        (Stage::Declare { count }, Action::DeclareDrawSplit { sites }) if sites <= count => {
            let frames = draw.active_frames();
            frames
                .respond(player, Choice::Split(sites))
                .map_err(|_| "illegal declared draw choice")?;
            frames.set_stage(Stage::Draw {
                sites,
                spells: count - sites,
            });
            ask(state);
        }
        (
            Stage::Draw {
                mut sites,
                mut spells,
            },
            Action::DrawChoice { deck },
        ) => {
            let remaining = match deck {
                DeckChoice::Atlas => &mut sites,
                DeckChoice::Spellbook => &mut spells,
            };
            if *remaining == 0 {
                return Err("draw does not match declared split");
            }
            let frames = draw.active_frames();
            frames
                .respond(player, Choice::Take(deck))
                .map_err(|_| "illegal declared draw choice")?;
            frames.resolving_card = true;
            *remaining -= 1;
            frames.set_stage(if sites + spells == 0 {
                Stage::Complete
            } else {
                Stage::Draw { sites, spells }
            });
            if TRACE {
                let top = match deck {
                    DeckChoice::Atlas => state.players[player as usize].atlas.last(),
                    DeckChoice::Spellbook => state.players[player as usize].spellbook.last(),
                };
                if let Some(&card) = top {
                    trace.push(TraceHit {
                        card,
                        controller: player,
                        hook_kind: HookKind::DeclaredDraw {
                            source: draw.source,
                            site: deck == DeckChoice::Atlas,
                        },
                    });
                }
            }
            crate::resolution::draw::cards::<TRACE>(state, player, deck, 1, trace);
            if state.phase == Phase::Over {
                crate::resolution::draw::clear_pending_draws(state);
            } else if crate::resolution::draw::pending(state).is_none() {
                resume::<TRACE, R>(state, registry, trace);
            }
        }
        _ => return Err("illegal declared draw choice"),
    }
    Ok(())
}

pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(draw) = state.declared_draw.as_mut() else {
        return;
    };
    if let Some(frames) = draw.frames_mut()
        && frames.resolving_card
    {
        frames.finish_card();
        if !matches!(draw.stage(), Stage::Complete) {
            ask(state);
            return;
        }
    }
    if !matches!(draw.stage(), Stage::Complete) {
        return;
    }
    let draw = state.declared_draw.take().unwrap();
    // Resolve the rest of the ability before checking for victory or resuming
    // an interrupted movement, combat or death wave.
    if state.phase != Phase::Over {
        match draw.completion {
            Completion::AddArtifactLevel { id } => crate::catalog::equipment_rules::add_artifact_level(state, id),
            Completion::TeleportArtifact { id } => crate::catalog::equipment_rules::teleport_artifact(state, id),
            _ => {}
        }
    }
    let already_settling = state.death_flow.is_some();
    check_state_based_with::<TRACE, R>(state, registry, trace);
    if !already_settling && state.death_flow.is_some() {
        crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::DeclaredDraw(Box::new(draw)));
        return;
    }
    complete::<TRACE, R>(state, draw, registry, trace);
}

pub(crate) fn complete<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    draw: DeclaredDraw,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        draw.finish_canceled(state);
        return;
    }
    let continuation = match draw.progress {
        Progress::Queued(_) => unreachable!("completed declared draw was activated"),
        Progress::Active(frames) => frames.finish(),
    };
    match draw.completion {
        Completion::SkipTurn => {
            let skipped = &mut state.skipped_turns[draw.player as usize];
            *skipped = skipped.saturating_add(1);
        }
        Completion::Resume | Completion::AddArtifactLevel { .. } | Completion::TeleportArtifact { .. } => {}
        Completion::GrantMovement { unit_id, steps } => {
            if let Some(idx) = state.unit_index(unit_id)
                && !state.unit_cannot_be_modified(&state.units[idx])
            {
                let unit = &mut state.units[idx];
                unit.temp_movement = unit.temp_movement.saturating_add(steps);
                state.refresh_ongoing_effects();
            }
        }
        Completion::ResolveSpell { owner } => {
            state.put_in_cemetery(owner, draw.source)
        }
    }
    if !state.declared_draw_queue.is_empty() {
        let next = state.declared_draw_queue.remove(0);
        activate(state, next, continuation);
        return;
    }
    match continuation {
        Some(Continuation::MoveAttack(movement)) => {
            movement.resume::<TRACE, R>(state, registry, trace);
        }
        Some(Continuation::WaveOfEviction(wave)) => wave.resume::<TRACE, R>(state, registry, trace),
        Some(Continuation::Avalanche(sweep)) => sweep.resume::<TRACE, R>(state, registry, trace),
        Some(Continuation::Defense(defense)) => defense.resume::<TRACE, R>(state, registry, trace),
        Some(Continuation::Combat(combat)) => combat.resume::<TRACE, R>(state, registry, trace),
        Some(Continuation::TeleportSpell(zone)) => zone.after_deaths(state),
        Some(Continuation::Blink) => crate::catalog::blink::resume::<TRACE, R>(state, registry, trace),
        // The Immortal Throne draws for a site before the rest of that site play, such as Pathfinder's move.
        None => crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace),
    }
}

impl DeclaredDraw {
    pub(crate) fn finish_canceled(&self, state: &mut GameState) {
        if let Completion::ResolveSpell { owner } = self.completion {
            state.put_in_cemetery(owner, self.source);
        }
        if let Some(caller) = self.caller() {
            caller.finish_canceled(state);
        }
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    if let Some(draw) = state.declared_draw.take() {
        draw.finish_canceled(state);
    }
    for draw in std::mem::take(&mut state.declared_draw_queue) {
        draw.finish_canceled(state);
    }
}
