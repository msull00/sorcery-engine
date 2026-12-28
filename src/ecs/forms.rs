//! Paid spell continuations and temporary unit components on existing auras.
use super::access::{AccessPayload, AccessPrompt};
use super::geometry::{self, Footprint, squares};
use super::lifecycle::{NewEntity, SpawnPlan};
use crate::cards::CardId;
use crate::effects::{ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply};
use crate::grid::{
    ALL_SQUARES_MASK, Border, CardinalDirection, GRID_H, GRID_W, Loc, Region, bit, xy_of,
};
use crate::casting::permanent::Paid;
use crate::state::{Aura, GameState, PlayerId};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Spell {
    Permanent(Paid),
    Collection {
        entry: crate::summon::MinionEntry,
        blocked: bool,
        source: CardId,
        offering: Option<crate::collection::Offering>,
    },
    Magic(crate::unit_magic::PreparedMagic, PlayerId),
    DodgeRoll,
    Valor,
}

impl Spell {
    pub(crate) fn collection_sylvan_sites(self) -> u32 {
        let Self::Collection { entry, .. } = self else { unreachable!("collection spell payment") };
        entry.sylvan_sites()
    }

    pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        player: PlayerId,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        match self {
            Self::Permanent(p) => p.resolve::<TRACE, R>(state, player, registry, trace),
            Self::Collection {
                entry,
                blocked,
                source,
                offering,
            } => {
                let entered = if let Some(renewed) = entry.renew(state) {
                    renewed.enter(state, blocked)
                } else {
                    entry.cancel_paid(state);
                    None
                };
                if TRACE {
                    trace.push(TraceHit {
                        card: source,
                        controller: player,
                        hook_kind: crate::effects::HookKind::CollectionCast,
                    });
                }
                if let Some(unit_id) = entered {
                    crate::engine::finish_minion_entry::<TRACE, R>(state, unit_id, registry, trace);
                }
                crate::collection::bury_offering(state, offering);
            }
            Self::Magic(m, owner) => m.resolve::<TRACE, R>(state, owner, registry, trace),
            Self::DodgeRoll => crate::combat::resume_dodge_roll_cast(state),
            Self::Valor => crate::combat::resume_valor_cast::<TRACE, R>(state, registry, trace),
        }
    }

    pub(crate) fn cancel_collection_cast(self, state: &mut GameState) {
        let Self::Collection { entry, offering, .. } = self else {
            unreachable!("collection spell payment");
        };
        entry.cancel_paid(state);
        crate::collection::bury_offering(state, offering);
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Choice {
    Animation {
        player: PlayerId,
        spell: Spell,
    },
    Copy {
        player: PlayerId,
        owner: PlayerId,
        card: CardId,
        source: u16,
        anchors: u32,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
        copied_token: bool,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
        banish_after_entry: bool,
    },
    Placement {
        player: PlayerId,
        id: u16,
        anchors: u32,
    },
    ShrinkAvatar { player: PlayerId, id: u16 },
}

fn shape(mask: u32) -> Option<(Option<Footprint>, u8)> {
    for f in [
        None,
        Some(Footprint::TwoByTwo),
        Some(Footprint::Horizontal),
        Some(Footprint::Vertical),
    ] {
        if let Some(s) = squares(mask).find(|&s| geometry::square_mask(f, s) == mask) {
            return Some((f, s));
        }
    }
    None
}

fn eligible(state: &GameState, player: PlayerId, spell: Spell) -> impl Iterator<Item = u16> + '_ {
    let reserve = usize::from(match spell {
        Spell::Collection { .. } => true,
        Spell::Permanent(p) => p.reserves_unit(),
        _ => false,
    });
    let targetable = animation_source(state, player).map(|index| &state.units[index]);
    animation_targets(state, targetable, reserve)
}

pub(crate) fn animation_source(state: &GameState, player: PlayerId) -> Option<usize> {
    let index = state.unit_index(state.players[usize::from(player)].avatar_unit_id)?;
    let source = &state.units[index];
    let animates = |card: CardId| matches!(card.animation_rule(), Some(crate::generated_rule_permissions::AnimationRule::OnCastMayAnimateAuraUntilNextStart {..}));
    (!source.silenced && !source.is_disabled() && crate::abilities_layer::has_rule(state, source, animates))
        .then_some(index)
}

fn animation_targets<'a>(
    state: &'a GameState,
    source: Option<&crate::state::Unit>,
    reserve: usize,
) -> impl Iterator<Item = u16> + 'a {
    let targetable = source
        .map_or(0, |u| {
            if matches!(u.card.animation_rule(),Some(crate::generated_rule_permissions::AnimationRule::OnCastMayAnimateAuraUntilNextStart {same_region:false})) {return ALL_SQUARES_MASK;}
            let regions = geometry::regions_at(
                state,
                Loc {
                    sq: u.sq,
                    region: u.region,
                },
            );
            let terrain = state.terrain_masks();
            let mut mask = 0;
            for sq in squares(ALL_SQUARES_MASK) {
                let region = if terrain.void & bit(sq) != 0 {
                    Region::Void
                } else {
                    Region::Surface
                };
                if regions & geometry::regions_at(state, Loc { sq, region }) != 0 {
                    mask |= bit(sq);
                }
            }
            mask
        });
    state
        .auras
        .iter()
        .filter(move |a| {
            a.sq_mask & targetable != 0
                && (a.animation.is_some() || state.units.remaining_capacity() > reserve)
                && shape(a.sq_mask).is_some()
        })
        .map(|a| a.id)
}

pub(crate) fn cast_animation_targets(
    state: &GameState,
    source: (u16, CardId),
    reserve: usize,
) -> impl Iterator<Item = u16> + '_ {
    let avatar = state.unit_index(source.0).map(|index| &state.units[index]);
    let avatar = avatar.filter(|unit| unit.physical_card() == source.1 && !unit.marked_for_death);
    animation_targets(state, avatar, reserve)
}

pub(crate) fn resolve_animation<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    source: (u16, CardId),
    aura_id: u16,
    trace: &mut Vec<TraceHit>,
) {
    if cast_animation_targets(state, source, 0).any(|id| id == aura_id) {
        animate_with_trace::<TRACE>(state, player, aura_id, trace);
    }
}

impl AccessPayload for Choice {
    fn player(self) -> PlayerId {
        match self {
            Self::Animation { player, .. }
            | Self::Copy { player, .. }
            | Self::Placement { player, .. }
            | Self::ShrinkAvatar { player, .. } => player,
        }
    }
    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        match self {
            Self::Animation { spell, .. } => {
                offer(Action::AnimateAura { aura_id: None });
                for id in eligible(state, player, spell) {
                    offer(Action::AnimateAura { aura_id: Some(id) })
                }
            }
            Self::Copy { anchors, .. } => {
                for anchor_sq in squares(anchors) {
                    offer(Action::PlaceAuraCopy { anchor_sq })
                }
            }
            Self::Placement { anchors, .. } => {
                for anchor_sq in squares(anchors) {
                    offer(Action::PlaceOversized { anchor_sq })
                }
            }
            Self::ShrinkAvatar { id, .. } => {
                let unit = &state.units[state.unit_index(id).expect("pending Avatar shrink")];
                for plan in geometry::avatar_shrinks(state, unit) {
                    offer(Action::ShrinkAvatar { unit_id: id, keep: plan.keep, dest: plan.dest });
                }
            }
        }
    }
}

pub(crate) fn cast<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    spell: Spell,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == crate::state::Phase::Over {
        return;
    }
    if let Spell::Magic(magic, owner) = spell
        && crate::casting::reactions::start::<TRACE, R>(state, magic, owner, registry, trace)
    {
        return;
    }
    after_cast_reactions::<TRACE, R>(state, player, spell, registry, trace);
}

pub(crate) fn after_cast_reactions<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    spell: Spell,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if !state.auras.is_empty() && eligible(state, player, spell).next().is_some() {
        state.form_choice = Some(AccessPrompt::new(
            state,
            Choice::Animation { player, spell },
        ));
    } else {
        spell.resolve::<TRACE, R>(state, player, registry, trace)
    }
}

fn animate(state: &mut GameState, player: PlayerId, id: u16) {
    let row = state.auras.iter_mut().find(|a| a.id == id).unwrap();
    let previous = row.animation;
    row.animation = Some(previous.unwrap_or(0) | (1 << player));
    if previous.is_some() {
        return;
    }
    let a = *row;
    let (footprint, sq) = shape(a.sq_mask).unwrap();
    let region = if state.terrain_masks().void & bit(sq) != 0 {
        Region::Void
    } else {
        Region::Surface
    };
    let mut u = crate::summon::entry_unit(state, a.card, a.owner, a.controller, Loc { sq, region });
    u.id = id;
    u.entered_turn = a.entered_turn;
    u.footprint = footprint;
    u.copied_from = a.copied_from;
    u.mesmerism = a.mesmerism;
    state.units.push(u);
    state.refresh_ongoing_effects();
}

fn animate_with_trace<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    id: u16,
    trace: &mut Vec<TraceHit>,
) {
    animate(state, player, id);
    if TRACE {
        trace.push(TraceHit {
            card: state.avatar_of(player).unwrap().card,
            controller: player,
            hook_kind: crate::effects::HookKind::SpellCast,
        });
    }
}

fn moved_border(mut border: Border, sq: u8) -> Border {
    use CardinalDirection::*;
    border.square = match border.direction {
        West => East.adjacent(sq, true).unwrap(),
        South => North.adjacent(sq, true).unwrap(),
        _ => sq,
    };
    border
}

pub(crate) fn sync_auras(state: &mut GameState) {
    for a in &mut state.realm.auras {
        if a.animation.is_some()
            && let Some(u) = state.realm.units.iter().find(|u| u.id == a.id)
        {
            a.sq_mask = geometry::occupied_squares(u);
            a.border = a.border.map(|b| moved_border(b, u.sq));
        }
    }
}

pub(crate) fn aura_controller(state: &GameState, aura: &Aura) -> PlayerId {
    aura.animation
        .and_then(|_| state.unit_index(aura.id))
        .map_or_else(|| aura.unanimated_controller(), |index| state.units[index].controller)
}

pub(crate) fn aura_is_silenced(state: &GameState, aura: &Aura) -> bool {
    aura.animation
        .and_then(|_| state.unit_index(aura.id))
        .is_some_and(|index| state.units[index].silenced)
}

pub(crate) fn expire(state: &mut GameState, player: PlayerId) {
    for index in 0..state.auras.len() {
        let a = &mut state.auras[index];
        if let Some(mask) = a.animation {
            let remaining = mask & !(1 << player);
            a.animation = (remaining != 0).then_some(remaining);
            let id = a.id;
            if remaining == 0
                && let Some(i) = state.unit_index(id)
            {
                state.auras[index].mesmerism = state.units[i].mesmerism;
                super::lifecycle::commit_unit_removal(state, i);
            }
        }
    }
}

pub(crate) fn remove_aura_form(state: &mut GameState, id: u16) {
    if let Some(i) = state
        .auras
        .iter()
        .position(|a| a.id == id && a.animation.is_some())
    {
        super::lifecycle::take_aura(state, i);
    }
}

pub(crate) fn copy_anchors(state: &GameState, id: u16, dest: Loc) -> u32 {
    if state.auras.remaining_capacity() == 0 || state.next_id == 0 || dest.region != Region::Surface {
        return 0;
    }
    let Some(i) = state.unit_index(id) else {
        return 0;
    };
    let f = state.units[i].footprint;
    squares(ALL_SQUARES_MASK)
        .filter(|&s| {
            geometry::fits(s, f, state.edges_connected())
                && geometry::square_mask(f, s) & bit(dest.sq) != 0
        })
        .fold(0, |m, s| m | bit(s))
}

pub(crate) fn can_copy(state: &GameState, id: u16, dest: Loc) -> bool {
    copy_anchors(state, id, dest) != 0
}

pub(crate) fn copy<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    copy: super::identity::EntryCopy,
    source: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let anchors = copy_anchors(state, source, copy.dest);
    let choice = Choice::Copy {
        player: copy.player,
        owner: copy.owner,
        card: copy.card,
        source,
        anchors,
        copied_token: copy.copied_token,
        banish_after_entry: copy.banish_after_entry,
    };
    if anchors.count_ones() == 1 {
        place_copy::<TRACE, R>(
            state,
            choice,
            anchors.trailing_zeros() as u8,
            registry,
            trace,
        )
    } else {
        state.form_choice = Some(AccessPrompt::new(state, choice))
    }
}

fn place_copy<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    choice: Choice,
    sq: u8,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Choice::Copy {
        player,
        owner,
        card,
        source,
        copied_token,
        banish_after_entry,
        ..
    } = choice
    else {
        unreachable!()
    };
    let row = copied_aura(state, card, owner, player, source, sq).expect("reserved aura copy");
    let entry = SpawnPlan::prepare(state, NewEntity::Aura(row)).expect("reserved aura copy");
    let entry = if copied_token { entry.as_copied_token() } else { entry };
    let id = state.next_id;
    if banish_after_entry {
        state.pending_entry_copy = Some(id);
    }
    Paid::Aura(entry, row.card, sq, row.sq_mask).resolve::<TRACE, R>(state, player, registry, trace);
    if banish_after_entry {
        let mut batch = crate::summon::EntryBatch::default();
        batch.banish_after_entry(id);
        batch.resume::<TRACE, R>(state, registry, trace);
    }
}

pub(crate) fn copied_aura(
    state: &GameState,
    card: CardId,
    owner: PlayerId,
    player: PlayerId,
    source: u16,
    sq: u8,
) -> Option<Aura> {
    let aura = state.auras.iter().find(|aura| aura.id == source)?;
    let (footprint, _) = shape(aura.sq_mask)?;
    Some(Aura {
        id: 0,
        card: aura.card,
        animation: None,
        copied_from: Some(card),
        mesmerism: None,
        owner,
        controller: player,
        sq_mask: geometry::square_mask(footprint, sq),
        entered_turn: state.turn,
        entered_at: state.next_effect_timestamp,
        border: aura.border.map(|border| moved_border(border, sq)),
    })
}

pub(crate) fn finish_effect_aura<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    aura: Aura,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let (_, anchor_sq) = shape(aura.sq_mask).expect("valid summoned aura shape");
    crate::casting::permanent::finish_aura::<TRACE, R>(
        state, aura.controller, aura.card, anchor_sq, aura.sq_mask, registry, trace,
    );
}

// Distances are measured across the old seam, legality on the new board.
pub(crate) fn settle_edges(state: &mut GameState) -> bool {
    if state.form_choice.is_some()
        || !state
            .units
            .iter()
            .any(|u| u.footprint.is_some() && !geometry::fits(u.sq, u.footprint, false))
        || state.edges_connected()
    {
        return false;
    }
    for i in 0..state.units.len() {
        let u = state.units[i];
        if u.footprint.is_none()
            || geometry::fits(u.sq, u.footprint, false)
            || u.death_request.is_some()
            || u.marked_for_death
            || u.defer_death_retry
        {
            continue;
        }
        let terrain = state.terrain_masks();
        let region = if u.is_avatar { Region::Surface } else { u.region };
        let (x, y) = xy_of(u.sq);
        let mut best = usize::MAX;
        let mut anchors = 0;
        for sq in squares(ALL_SQUARES_MASK) {
            if !geometry::legal_placement(
                state,
                &u,
                Loc {
                    sq,
                    region,
                },
                terrain,
            ) {
                continue;
            }
            let (a, b) = xy_of(sq);
            let dx = x.abs_diff(a);
            let dy = y.abs_diff(b);
            let dist = dx.min(GRID_W - dx) + dy.min(GRID_H - dy);
            if dist < best {
                best = dist;
                anchors = 0
            }
            if dist == best {
                anchors |= bit(sq)
            }
        }
        match anchors.count_ones() {
            0 if u.is_avatar && matches!(u.footprint, Some(Footprint::Dynamic(_))) => {
                state.form_choice = Some(AccessPrompt::new(
                    state,
                    Choice::ShrinkAvatar { player: u.controller, id: u.id },
                ));
                return true;
            }
            0 => state.units[i].request_destruction(),
            1 => state.relocate_unit(i, anchors.trailing_zeros() as u8, region, false),
            _ => {
                state.form_choice = Some(AccessPrompt::new(
                    state,
                    Choice::Placement {
                        player: u.controller,
                        id: u.id,
                        anchors,
                    },
                ));
                return true;
            }
        }
    }
    false
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let choice = state.form_choice.as_ref().unwrap().payload();
    AccessPrompt::complete(
        &mut state.form_choice,
        player,
        action,
        "invalid form choice",
    )?;
    match (choice, action) {
        (Choice::Animation { spell, .. }, Action::AnimateAura { aura_id }) => {
            if let Some(id) = aura_id {
                animate_with_trace::<TRACE>(state, player, id, trace);
            }
            spell.resolve::<TRACE, R>(state, player, registry, trace);
        }
        (Choice::Copy { .. }, Action::PlaceAuraCopy { anchor_sq }) => {
            place_copy::<TRACE, R>(state, choice, anchor_sq, registry, trace)
        }
        (Choice::Placement { id, .. }, Action::PlaceOversized { anchor_sq }) => {
            let i = state.unit_index(id).unwrap();
            let unit = state.units[i];
            let region = if unit.is_avatar { Region::Surface } else { unit.region };
            state.relocate_unit(i, anchor_sq, region, false);
            settle_edges(state);
        }
        (Choice::ShrinkAvatar { id, .. }, Action::ShrinkAvatar { keep, dest, .. }) => {
            let index = state.unit_index(id).expect("pending Avatar shrink");
            let plan = geometry::avatar_shrinks(state, &state.units[index])
                .into_iter()
                .find(|plan| (plan.keep, plan.dest) == (keep, dest))
                .expect("accepted Avatar shrink");
            super::relocate::shrink_avatar(state, index, plan);
            crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        _ => unreachable!(),
    }
    Ok(())
}
