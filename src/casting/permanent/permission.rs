//! Source eligibility, payment and physical ownership at declaration and commit.
use crate::engine::{TopCast};
use super::{Declaration, top_cast_artifacts, can_copy_cemetery_minion, private_spells, source_allows_target};
use crate::cards::{CardId, CardType};
use crate::engine::{Action, CastSource};
use crate::casting::minion as minion_cast;
use crate::state::{GameState, PlayerId};

use crate::generated_rule_permissions::TopAccess::*;
enum Base {
    Normal,
    Reduced(u16),
    Free,
}
pub(super) struct Terms {
    base: Base,
    pub(super) access: u16,
    pub(super) waive_threshold: bool,
}
impl Terms {
    pub(super) fn for_cast(state: &GameState, player: PlayerId, source: CastSource) -> Self {
        let mut terms = Self {
            base: Base::Normal,
            access: 0,
            waive_threshold: false,
        };
        match source {
            CastSource::Document { .. } | CastSource::Cemetery(_) | CastSource::BanishForCopy { .. } => {
                terms.access = u16::from(crate::collection::access_cost(state));
                if matches!(source, CastSource::BanishForCopy { .. })
                    && state.avatar_of(player).is_some_and(|a| a.deaths_door)
                {
                    terms.base = Base::Free;
                }
            }
            CastSource::SpellbookTop(TopCast::AtArtifact { .. }) => terms.base = Base::Reduced(1),
            CastSource::Plundered(_) => terms.waive_threshold = true,
            CastSource::Collection(_)
            | CastSource::SpellbookTop(TopCast::Card(_))
            | CastSource::Hand(_)
            | CastSource::Private(_)
            | CastSource::Stolen(_) => {}
        }
        terms
    }
    pub(super) fn base(&self, cost: u16) -> u16 {
        match self.base {
            Base::Normal => cost,
            Base::Free => 0,
            Base::Reduced(n) => cost.saturating_sub(n),
        }
    }
}
pub(super) fn cemetery_card(card: CardId, with_origin: bool) -> bool {
    crate::generated_cards::casts_minion_from_cemetery(card)
        || (with_origin && crate::generated_effects::casts_from_cemetery(card))
}
pub(crate) fn top_reader(state: &GameState, player: PlayerId, unit: &crate::state::Unit) -> bool {
    state.active_player == player
        && unit.controller == player
        && !unit.silenced
        && !unit.is_disabled()
        && !unit.marked_for_death
        && crate::abilities_layer::cards(state, unit)
            .into_iter()
            .any(|card| matches!(card.top_access(), Some(ReadOwnMagic {include_start}) if state.phase == crate::state::Phase::Main || (include_start && state.phase == crate::state::Phase::Start)))
}

pub(super) fn public_sources(state: &GameState, player: PlayerId, candidate: Option<CardId>) -> impl Iterator<Item = &crate::state::Unit> {
    state.units.iter().filter(move |u| {
        !u.silenced
            && !u.is_disabled()
            && !u.marked_for_death
            && crate::abilities_layer::cards(state, u)
                .into_iter()
                .any(|card| matches!(card.top_access(), Some(RevealMinionsHere {evil_only}) if !evil_only || candidate.is_none_or(|c| state.evil_in_hand(player, c))))
    })
}
pub(super) fn top_minion_here(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    target: crate::engine::CastTarget,
) -> bool {
    let crate::engine::CastTarget::Minion { dest, .. } = target else {
        return false;
    };
    card.def().cast_type() == CardType::Minion
        && public_sources(state, player, Some(card)).any(|u| crate::ecs::geometry::occupies(state, u, dest))
}
impl Declaration {
    pub(super) fn card(
        self,
        state: &GameState,
        player: PlayerId,
    ) -> Result<(CardId, PlayerId), &'static str> {
        let own = &state.players[usize::from(player)];
        match self.source {
            CastSource::Document { artifact_id, owner, index } => super::document::resolve(state,player,self,artifact_id,owner,index).ok_or("invalid document cast"),
            CastSource::Collection(_) => Err("no collection choice pending"),
            CastSource::Hand(index) => own
                .hand
                .get(index)
                .copied()
                .map(|card| (crate::catalog::equipment_rules::hand_spell(state, player, card), player))
                .ok_or("invalid hand idx"),
            CastSource::Cemetery(index) => state
                .controlled_cemetery(player)
                .get(index)
                .copied()
                .filter(|&card| cemetery_card(card, self.origin.is_some()))
                .map(|card| (card, state.effective_cemetery_owner(player)))
                .ok_or("minion cannot be cast from the cemetery"),
            CastSource::BanishForCopy { owner, index } => {
                if !can_copy_cemetery_minion(state, player)
                    || usize::from(owner) >= state.players.len()
                    || crate::catalog::site_triggers::cemetery_protected_from_opponent(state, owner, player)
                {
                    return Err("cemetery copying unavailable");
                }
                state
                    .players
                    .get(usize::from(owner))
                    .and_then(|p| p.cemetery.get(index))
                    .copied()
                    .filter(|card| card.def().cast_type() == CardType::Minion)
                    .map(|card| (card, owner))
                    .ok_or("invalid cemetery copy")
            }
            CastSource::Stolen(index) => state
                .pith_spells
                .get(index)
                .filter(|spell| spell.imp == self.caster_id)
                .map(|spell| (spell.card, spell.owner))
                .ok_or("invalid stolen spell"),
            CastSource::Private(index) => private_spells(state, self.caster_id)
                .nth(index)
                .map(|(_, spell)| (spell.card, spell.owner))
                .ok_or("invalid private spell"),
            CastSource::Plundered(index) => state
                .plundered_spell_at(player, index)
                .map(|card| (card, 1 - player))
                .ok_or("invalid plundered spell"),
            CastSource::SpellbookTop(TopCast::Card(expected)) => {
                if own.spellbook.last() != Some(&expected) {
                    return Err("spellbook cast unavailable");
                }
                let magic = expected.def().card_type == CardType::Magic
                    && !crate::generated_effects::is_combat_spell(expected)
                    && state
                        .unit_index(self.caster_id)
                        .is_some_and(|i| top_reader(state, player, &state.units[i]))
                    && crate::unit_magic::MagicRequest::from_cast_target(
                        self.caster_id,
                        self.target,
                    )
                    .is_some();
                if state.phase != crate::state::Phase::Main
                    || state.active_player != player
                    || !(magic || top_minion_here(state, player, expected, self.target))
                {
                    return Err("spellbook cast unavailable");
                }
                Ok((expected, player))
            }
            CastSource::SpellbookTop(TopCast::AtArtifact { artifact_id: id }) => {
                if state.phase != crate::state::Phase::Main
                    || !top_cast_artifacts(state, player).any(|artifact| artifact.id == id)
                    || !source_allows_target(state, player, self.source, self.target)
                {
                    return Err("cast the top card at the granting artifact in your main phase");
                }
                own.spellbook
                    .last()
                    .copied()
                    .filter(|&card| minion_cast::is_dragon(card))
                    .map(|card| (card, player))
                    .ok_or("the top spell is not a Dragon")
            }
        }
    }

    pub(super) fn remove_card(self, state: &mut GameState, player: PlayerId) {
        let own = &mut state.players[usize::from(player)];
        match self.source {
            CastSource::Document { artifact_id, owner, index } => {
                state.artifact_used_turn.push((artifact_id,state.turn));
                if matches!(self.target,crate::engine::CastTarget::Minion { .. }) {
                    state.players[owner as usize].remove_cemetery_card(index);
                } else {
                    own.collection.remove(index);
                }
            }
            CastSource::Collection(_) => unreachable!("collection casts resolve inside their prompt"),
            CastSource::Hand(index) => {
                own.remove_hand_card(index);
            }
            CastSource::Cemetery(index) => {
                let owner = state.effective_cemetery_owner(player);
                state.players[usize::from(owner)].remove_cemetery_card(index);
            }
            CastSource::BanishForCopy { owner, index } => {
                let grave = &mut state.players[usize::from(owner)];
                let card = grave.remove_cemetery_card(index);
                grave.banished.push(card);
                state.cemetery_copy_used_turn[usize::from(player)] = Some(state.turn);
            }
            CastSource::Stolen(index) => {
                state.pith_spells.remove(index);
            }
            CastSource::Private(index) => {
                let slot = private_spells(state, self.caster_id)
                    .nth(index)
                    .expect("validated private spell")
                    .0;
                state.private_spells.remove(slot);
            }
            CastSource::Plundered(index) => {
                state.players[usize::from(1 - player)].remove_cemetery_card(index);
            }
            CastSource::SpellbookTop(_) => {
                own.take_spellbook_top().expect("validated top spell");
            }
        }
    }
}

/// Project an actor's current legal offer. Never cache a zone index across actions.
/// The caller must obtain actions from the engine, including for hidden sources.
pub fn offered_spell(s: &GameState, p: PlayerId, a: Action) -> Option<CardId> {
    use Action::*;
    let i = match a {
        CastResponse { source, caster_id, target } => {
            return crate::combat::magic::offered_response(s, p, source, caster_id, target);
        }
        CastMinion { hand_idx, .. }
        | CastMagic { hand_idx, .. }
        | CastMagicWithX { hand_idx, .. }
        | CastArtifact { hand_idx, .. }
        | CastCarriedArtifact { hand_idx, .. }
        | CastAura { hand_idx, .. }
        | CastBorderAura { hand_idx, .. }
        | CastSiteMagic { hand_idx, .. } => hand_idx as usize,
        CastMinionWithCaster { hand_idx, .. } | CastFacingArtifact { hand_idx, .. } => hand_idx,
        CastSpell { source: CastSource::Collection(card), .. } => return Some(card),
        CastSpell { .. }
        | CastSpellFrom { .. }
        | CastCemeteryMinion { .. } => {
            return Declaration::from_action(s, p, a)
                .card(s, p)
                .ok()
                .map(|(card, _)| card);
        }
        CastByBanishment { cemetery_idx, .. } | CastCemeteryMagic { cemetery_idx, .. } => {
            return s.controlled_cemetery(p).get(cemetery_idx).copied();
        }
        CastPlunderedSiteMagic { cemetery_idx, .. } => {
            return s.plundered_spell_at(p, cemetery_idx);
        }
        CastFree { card, .. } | CastBuriedMagic { card, .. } => {
            return Some(card);
        }
        _ => return None,
    };
    let physical = *s.players[p as usize].hand.get(i)?;
    Some(crate::catalog::equipment_rules::hand_spell(s, p, physical))
}
