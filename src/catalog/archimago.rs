//! Select physical cemetery cards to banish, then cast one legal Magic copy.
use crate::engine::CemeteryCard;
use smallvec::SmallVec;
use crate::generated_rule_permissions::{AvatarCastMode,COPY_OFFERINGS};

use crate::cards::{CardId, CardType};
use crate::ecs::prompt::PromptFrame;
use crate::effects::{HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply};
use crate::state::{GameState, PlayerId};
use crate::unit_magic::{MagicRequest, PreparedMagic};

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Archimago {
    selection: SmallVec<[usize; COPY_OFFERINGS]>,
    copies: Option<[CardId; COPY_OFFERINGS]>,
    prompt: PromptFrame<CardId, Action>,
}

impl Archimago {
    pub(crate) fn chooser(&self) -> PlayerId {
        self.prompt.chooser()
    }

    pub(crate) fn actions(&self, player: PlayerId, out: &mut Vec<Action>) {
        out.extend_from_slice(self.prompt.choices(player));
    }

    pub(crate) fn copies(&self, viewer: PlayerId) -> Option<[CardId; COPY_OFFERINGS]> {
        (self.chooser() == viewer).then_some(self.copies).flatten()
    }
}

pub(crate) fn offer(state: &GameState, player: PlayerId, host: &crate::state::Unit, out: &mut Vec<Action>) {
    if host.is_avatar && available_to(state, player, host, host.card) {
        out.push(Action::CopyFromCemetery { source_id: host.id });
    }
}

fn available_to(state: &GameState, player: PlayerId, unit: &crate::state::Unit, definition: CardId) -> bool {
    matches!(definition.avatar_cast_mode(), Some(AvatarCastMode::BanishCemeteryMagicCopyOne { .. })) && !unit.silenced && !unit.is_disabled()
        && state.available_mana(player) >= u16::from(crate::collection::access_cost(state))
        && state.controlled_cemetery(player)
            .iter()
            .filter(|card| card.def().card_type == CardType::Magic)
            .take(COPY_OFFERINGS)
            .count()
            == COPY_OFFERINGS
}

fn choose_offerings(state: &mut GameState, player: PlayerId, definition: CardId, selection: SmallVec<[usize; COPY_OFFERINGS]>) {
    let owner = state.effective_cemetery_owner(player);
    let choices: SmallVec<[Action; 4]> = state.players[usize::from(owner)]
        .cemetery
        .iter()
        .enumerate()
        .filter(|(index, card)| {
            card.def().card_type == CardType::Magic && !selection.contains(index)
        })
        .map(|(index, _)| Action::ChooseCemeteryCard {
            card: Some(CemeteryCard { owner, index }),
        })
        .chain(std::iter::once(Action::ChooseCemeteryCard { card: None }))
        .collect();
    let prompt = PromptFrame::open(state, player, definition, choices);
    state.archimago = Some(Box::new(Archimago {
        selection,
        copies: None,
        prompt,
    }));
}

pub(crate) fn start(state: &mut GameState, player: PlayerId, source_id: u16) -> Result<(), &'static str> {
    let avatar = state.avatar_of(player).filter(|host| host.id == source_id).ok_or("invalid cemetery copy source")?;
    if !available_to(state, player, avatar, avatar.card) {
        return Err("Archimago needs three Magic spells and any cemetery access cost");
    }
    choose_offerings(state, player, avatar.card, SmallVec::new());
    Ok(())
}

fn choose_copy<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    definition: CardId,
    offering: &mut [usize; COPY_OFFERINGS],
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let access = crate::collection::access_cost(state);
    state.record_mana_spent(player, u16::from(access));
    let owner = state.effective_cemetery_owner(player);
    let seat = &mut state.players[usize::from(owner)];
    offering.sort_unstable_by(|left, right| right.cmp(left));
    let copies = offering.map(|index| seat.cemetery[index]);
    for &index in offering.iter() {
        let card = seat.remove_cemetery_card(index);
        seat.banished.push(card);
    }
    if TRACE {
        trace.push(TraceHit {
            card: definition,
            controller: player,
            hook_kind: HookKind::Activate,
        });
    }

    let mut choices = Vec::new();
    for (index, card) in copies.into_iter().enumerate() {
        // Duplicate physical offerings pay separately but produce one equivalent choice.
        if state.spell_prohibited(card) || copies[..index].contains(&card) {
            continue;
        }
        let casters = state
            .units
            .iter()
            .filter(|caster| state.can_cast_spells(player, caster))
            .map(|caster| caster.id)
            .chain(state.artifacts.iter().filter_map(|artifact| {
                crate::casting::permanent::artifact_caster(state, player, artifact.id, card)
                    .map(|caster| caster.id)
            }));
        for caster in casters {
            crate::casting::permanent::offer_magic_copy(
                state,
                player,
                card,
                caster,
                index as u8,
                registry,
                &mut choices,
            );
        }
    }
    if !choices.is_empty() {
        let prompt = PromptFrame::open(state, player, definition, SmallVec::from_vec(choices));
        state.archimago = Some(Box::new(Archimago {
            selection: SmallVec::new(),
            copies: Some(copies),
            prompt,
        }));
    }
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let pending = state.archimago.as_ref().expect("pending Archimago ability");
    if !pending.prompt.choices(player).contains(&action) {
        return Err("illegal Archimago choice");
    }
    match action {
        Action::ChooseCemeteryCard { card } => {
            // A borrowed definition is installed only while declaring the action.
            // Keep its identity across replies and revalidate the grant before payment.
            let definition = pending.prompt.continuation();
            let mut selection = pending.selection.clone();
            if let Some(CemeteryCard { owner, index }) = card {
                if owner != state.effective_cemetery_owner(player) {
                    return Err("cemetery control changed");
                }
                selection.push(index);
                if selection.len() == COPY_OFFERINGS {
                    if !state.avatar_of(player).is_some_and(|unit| {
                        crate::abilities_layer::has_source(state, unit, definition)
                            && available_to(state, player, unit, definition)
                    }) {
                        return Err("Archimago ability is no longer available");
                    }
                    let seat = &mut state.players[usize::from(owner)];
                    if selection.iter().any(|&index| {
                        !seat
                            .cemetery
                            .get(index)
                            .is_some_and(|card| card.def().card_type == CardType::Magic)
                    }) {
                        return Err("one of the cemetery offerings is gone");
                    }
                    seat.banished
                        .try_reserve(COPY_OFFERINGS)
                        .map_err(|_| "cannot reserve offerings")?;
                }
            }
            finish_prompt(state, player, action);
            match (card, selection.as_slice()) {
                (None, _) => {}
                (Some(_), chosen) if chosen.len() == COPY_OFFERINGS => {
                    let mut offerings: [usize; COPY_OFFERINGS] = chosen.try_into().expect("validated width");
                    choose_copy::<TRACE, R>(state, player, definition, &mut offerings, registry, trace);
                }
                (Some(_), _) => choose_offerings(state, player, definition, selection),
            }
        }
        Action::CastCopiedMagic {
            index,
            caster_id,
            origin,
            target,
        } => {
            let card = pending.copies.expect("pending Magic copies")[usize::from(index)];
            let mut request = MagicRequest::from_cast_target(caster_id, target)
                .ok_or("invalid copied Magic declaration")?;
            request.origin = origin;
            if let Some(result) = crate::casting::costs::declare_copy::<TRACE, R>(
                state, player, action, card, caster_id, false, registry, trace,
            ) {
                return result;
            }
            let cast = PreparedMagic::new(state, player, card, request)?.copied();
            cast.reserve_cemetery(state, player, registry)?;
            finish_prompt(state, player, action);
            cast.cast::<TRACE, R>(state, player, registry, trace);
        }
        _ => unreachable!("accepted Archimago choice"),
    }
    Ok(())
}

fn finish_prompt(state: &mut GameState, player: PlayerId, action: Action) {
    let mut pending = state.archimago.take().expect("pending Archimago ability");
    pending
        .prompt
        .accept(player, &action)
        .expect("offered Archimago choice");
    pending.prompt.finish();
}
