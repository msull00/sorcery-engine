use crate::engine::{TopCast};
mod permission;
mod document;
pub(crate) mod buried_magic;
pub(crate) mod inheritance;
use permission::Terms;
use crate::game::ActionError;
use crate::unit_magic::{MagicPayment, PreparedMagic};
pub(crate) use permission::top_reader;
pub use permission::offered_spell;
use crate::cards::{CardId, CardType};
use crate::ecs::lifecycle::{NewEntity, SpawnPlan};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit, aura_mask_2x2};
use crate::engine::{
    Action, CastSource, CastTarget, MinionCost, check_state_based_with, fire_genesis,
};
use crate::grid::{Border, CardinalDirection, Loc, NUM_SQUARES, Region, bit};
use crate::casting::minion as minion_cast;
use crate::stackvec::StackVec;
use crate::state::{Artifact, Aura, GameState, PlayerId};
use crate::summon::MinionEntry;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct PrivateSpell {
    pub(crate) caster: u16,
    pub(crate) owner: PlayerId,
    pub(crate) card: CardId,
    /// Whether the effect that drew it also makes its caster a Spellcaster, as Archangel Gabriel's does.
    pub(crate) lends_spellcaster: bool,
}

#[derive(Clone, Copy)]
struct Declaration {
    source: CastSource,
    caster_id: u16,
    origin: Option<Loc>,
    target: CastTarget,
}

impl Declaration {
    fn from_action(state: &GameState, player: PlayerId, action: Action) -> Self {
        use Action::*;
        let avatar = state.players[usize::from(player)].avatar_unit_id;
        if let CastSpellFrom { source, caster_id, origin, target } = action {
            return Self { source, caster_id, origin: Some(origin), target };
        }
        let (source, caster_id, target) = match action {
            CastSpell {
                source,
                caster_id,
                target,
            } => (source, caster_id, target),
            CastMinion {
                hand_idx,
                sq,
                region,
            } => (
                CastSource::Hand(hand_idx.into()),
                avatar,
                CastTarget::minion(Loc { sq, region }),
            ),
            CastMinionWithCaster {
                hand_idx,
                caster_id,
                sq,
                region,
            } => (
                CastSource::Hand(hand_idx),
                caster_id,
                CastTarget::minion(Loc { sq, region }),
            ),
            CastCemeteryMinion {
                cemetery_idx,
                sq,
                region,
            } => (
                CastSource::Cemetery(cemetery_idx),
                avatar,
                CastTarget::minion(Loc { sq, region }),
            ),
            CastArtifact {
                hand_idx,
                sq,
                region,
            } => (
                CastSource::Hand(hand_idx.into()),
                avatar,
                CastTarget::Artifact(Loc { sq, region }),
            ),
            CastFacingArtifact {
                hand_idx,
                sq,
                direction,
            } => (
                CastSource::Hand(hand_idx),
                avatar,
                CastTarget::FacingArtifact { sq, direction },
            ),
            CastCarriedArtifact { hand_idx, unit_id } => (
                CastSource::Hand(hand_idx.into()),
                avatar,
                CastTarget::CarriedArtifact { unit_id },
            ),
            CastAura {
                hand_idx,
                anchor_sq,
            } => (
                CastSource::Hand(hand_idx.into()),
                avatar,
                CastTarget::Aura { anchor_sq },
            ),
            CastBorderAura { hand_idx, border } => (
                CastSource::Hand(hand_idx.into()),
                avatar,
                CastTarget::BorderAura(border),
            ),
            _ => unreachable!("spell declaration"),
        };
        Self {
            source,
            caster_id,
            origin: None,
            target,
        }
    }

    fn action(self, state: &GameState, player: PlayerId) -> Action {
        if let Some(origin) = self.origin {
            return Action::CastSpellFrom { source: self.source, caster_id: self.caster_id, origin, target: self.target };
        }
        let avatar = state.players[usize::from(player)].avatar_unit_id;
        if let CastSource::Hand(index) = self.source {
            match self.target {
                CastTarget::Minion { dest: Loc { sq, region }, cost: MinionCost::NORMAL } => {
                    if avatar == self.caster_id
                        && let Ok(hand_idx) = u8::try_from(index)
                    {
                        return Action::CastMinion {
                            hand_idx,
                            sq,
                            region,
                        };
                    }
                    return Action::CastMinionWithCaster {
                        hand_idx: index,
                        caster_id: self.caster_id,
                        sq,
                        region,
                    };
                }
                CastTarget::FacingArtifact { sq, direction } if avatar == self.caster_id => {
                    return Action::CastFacingArtifact {
                        hand_idx: index,
                        sq,
                        direction,
                    };
                }
                _ => {}
            }
            if avatar == self.caster_id
                && let Ok(hand_idx) = u8::try_from(index)
            {
                match self.target {
                    CastTarget::Artifact(Loc { sq, region }) => {
                        return Action::CastArtifact {
                            hand_idx,
                            sq,
                            region,
                        };
                    }
                    CastTarget::CarriedArtifact { unit_id } => {
                        return Action::CastCarriedArtifact { hand_idx, unit_id };
                    }
                    CastTarget::Aura { anchor_sq } => {
                        return Action::CastAura {
                            hand_idx,
                            anchor_sq,
                        };
                    }
                    CastTarget::BorderAura(border) => {
                        return Action::CastBorderAura { hand_idx, border };
                    }
                    _ => {}
                }
            }
        }
        if let CastSource::Cemetery(cemetery_idx) = self.source
            && avatar == self.caster_id
            && let CastTarget::Minion { dest: Loc { sq, region }, cost: MinionCost::NORMAL } = self.target
        {
            return Action::CastCemeteryMinion {
                cemetery_idx,
                sq,
                region,
            };
        }
        Action::CastSpell {
            source: self.source,
            caster_id: self.caster_id,
            target: self.target,
        }
    }
}

pub(crate) fn cast_location(
    state: &GameState,
    caster: &crate::state::Unit,
    origin: Option<Loc>,
) -> Option<Loc> {
    match origin {
        Some(origin) => crate::ecs::geometry::occupies(state, caster, origin).then_some(origin),
        None => Some(Loc { sq: caster.sq, region: caster.region }),
    }
}

pub(crate) fn cast_origins(
    state: &GameState,
    caster: &crate::state::Unit,
    card: CardId,
) -> impl Iterator<Item = Option<Loc>> + use<> {
    let explicit = caster.footprint.is_some() && !crate::combat::projectile::is_projectile_spell(card);
    (!explicit).then_some(None).into_iter()
        .chain(crate::ecs::geometry::locations(state, caster).filter_map(move |at| explicit.then_some(Some(at))))
}

impl GameState {
    pub fn private_spell_at(&self, caster: u16, index: usize, viewer: PlayerId) -> Option<CardId> {
        let visible = self
            .unit_index(caster)
            .is_some_and(|index| self.units[index].controller == viewer)
            || self.artifacts.iter().any(|artifact| {
                artifact.id == caster && self.artifact_controller(artifact) == Some(viewer)
            });
        if !visible {
            return None;
        }
        private_spells(self, caster)
            .nth(index)
            .map(|(_, spell)| spell.card)
    }
}

/// Codex, Only It Can Cast. Grant Spellcaster on the local caster view
/// for this declaration only. The source has already identified the caster
/// and card, so an identical card in hand receives no extra permission.
/// A hand that a Spellcaster drew for itself grants nothing: "If Morgana's new form does not have the ability
/// to cast spells, she will not be able to cast them" (FAQ 4040ae41-c53f-457d-ad90-c31f7b2ebf3c).
impl crate::state::Unit {
    pub(crate) fn for_private_cast(mut self, state: &GameState, card: CardId) -> Self {
        if private_spells(state, self.id).any(|(_, spell)| spell.card == card && spell.lends_spellcaster) {
            self.extra_keywords.0 |= crate::cards::Keywords::SPELLCASTER;
        }
        self
    }
}

pub(crate) fn visible_casters(state: &GameState, player: PlayerId) -> impl Iterator<Item = u16> + '_ {
    state
        .units
        .iter()
        .filter(move |unit| unit.controller == player)
        .map(|unit| unit.id)
        .chain(
            state
                .artifacts
                .iter()
                .filter(move |artifact| state.artifact_controller(artifact) == Some(player))
                .map(|artifact| artifact.id),
        )
}

pub(crate) fn private_spells(
    state: &GameState,
    caster: u16,
) -> impl Iterator<Item = (usize, &PrivateSpell)> {
    state
        .private_spells
        .iter()
        .enumerate()
        .filter(move |(_, spell)| spell.caster == caster)
}

pub(crate) fn omphalos_elements(card: CardId) -> u8 {
    card.omphalos_elements()
}

pub(crate) fn artifact_caster(
    state: &GameState,
    player: PlayerId,
    id: u16,
    card: CardId,
) -> Option<&Artifact> {
    if state.spell_prohibited(card) { return None; }
    state.artifacts.iter().find(|artifact| {
        artifact.id == id
            && omphalos_elements(artifact.card) & card.def().elements.0 != 0
            && state.artifact_controller(artifact) == Some(player)
            && !state.artifact_silenced_by_acid_rain(artifact)
    })
}

// Targeting helpers use a caster's location and controller, including for
// spells cast by an artifact.
pub(crate) fn caster_at_artifact(
    state: &GameState,
    player: PlayerId,
    artifact: &Artifact,
) -> crate::state::Unit {
    let dest = Loc {
        sq: artifact.sq,
        region: artifact.region,
    };
    let mut caster = crate::summon::entry_unit(state, artifact.card, artifact.owner, player, dest);
    caster.id = artifact.id;
    caster
}

fn can_copy_cemetery_minion(state: &GameState, player: PlayerId) -> bool {
    state.cemetery_copy_used_turn[usize::from(player)] != Some(state.turn)
        && state.units.iter().any(|unit| {
            unit.controller == player
                && !unit.is_disabled()
                && !unit.silenced
                && crate::abilities_layer::has_rule(state, unit, |card| card.recasts_banished_dead_minion())
        })
}

fn top_cast_artifacts(state: &GameState, player: PlayerId) -> impl Iterator<Item = Artifact> + '_ {
    state.artifact_sources().filter(move |artifact| {
        state.active_player == player
            && matches!(state.phase, crate::state::Phase::Start | crate::state::Phase::Main)
            && artifact.card.casts_top_dragon_discount()
            && state.artifact_controller(artifact) == Some(player)
            && !state.artifact_silenced_by_acid_rain(artifact)
    })
}

pub(crate) fn revealed_spellbook_top(state:&GameState,player:PlayerId)->Option<CardId>{
    permission::public_sources(state,player,None).next()?;
    state.players[player as usize].spellbook.last().copied()
}

pub(crate) fn visible_spellbook_top(state:&GameState,player:PlayerId)->Option<CardId>{
    if state.units.iter().any(|u|permission::top_reader(state,player,u)) {
        state.players[player as usize].spellbook.last().copied()
    } else {
        revealed_spellbook_top(state,player).or_else(||artifact_top_look(state,player))
    }
}

pub(crate) fn artifact_top_look(state: &GameState, player: PlayerId) -> Option<CardId> {
    top_cast_artifacts(state, player).next()?;
    state.players[usize::from(player)].spellbook.last().copied()
}

fn source_allows_target(state: &GameState, player: PlayerId, source: CastSource, target: CastTarget) -> bool {
    match source {
        CastSource::SpellbookTop(TopCast::Card(card)) => permission::top_minion_here(state,player,card,target),
        CastSource::SpellbookTop(TopCast::AtArtifact { artifact_id: id }) => state.players[usize::from(player)].spellbook.last()
            .is_some_and(|&card| matches!(target, CastTarget::Minion { dest, .. } if summoned_at_artifact(state, id, card, dest))),
        _ => true,
    }
}

pub(crate) fn offer_hand(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    index: usize,
    out: &mut Vec<Action>,
) {
    for caster in minion_cast::hand_casters(state, player) {
        offer_permanent(state, player, card, CastSource::Hand(index), caster.id, out);
    }
    offer_artifact_casters(
        state,
        player,
        card,
        index,
        &crate::effects::NoopRegistry,
        out,
    );
}

pub(crate) fn offer_artifact_casters<R: ScriptRegistry>(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    index: usize,
    registry: &R,
    out: &mut Vec<Action>,
) {
    for artifact in &state.artifacts {
        if artifact_caster(state, player, artifact.id, card).is_none() {
            continue;
        }
        let source = CastSource::Hand(index);
        if card.def().card_type == CardType::Magic {
            let spell = PrivateSpell {
                owner: player,
                caster: artifact.id,
                card,
                lends_spellcaster: false,
            };
            offer_magic(state, player, spell, source, registry, out);
        } else {
            offer_permanent(state, player, card, source, artifact.id, out);
        }
    }
}

fn ambush_effect(state:&GameState,card:CardId,victim:&crate::state::Unit)->Option<crate::summon::CastEffect>{
    let crate::generated_rule_permissions::Ambush::KillMortal {silence_first} = card.ambush()?;
    (!victim.is_avatar && victim.is_alive()
        && state.effective_minion_types(victim) & crate::generated_cards::MORTAL_MINION_TYPE != 0)
        .then_some(crate::summon::CastEffect::Kill { victim:victim.id, silence_first })
}

pub(crate) fn offer_alternatives<R: ScriptRegistry>(
    state: &GameState,
    player: PlayerId,
    registry: &R,
    out: &mut Vec<Action>,
) {
    crate::catalog::animist::offer_hand(state, player, out);
    document::offer(state, player, registry, out);
    for (index, &card) in state.players[player as usize].hand.iter().enumerate() {
        if card.ambush().is_none() || state.spell_prohibited(card) {
            continue;
        }
        for u in minion_cast::hand_casters(state, player) {
            for origin in cast_origins(state, u, card) {
                let Some((_, base)) = caster_cost(state, player, card, u.id, origin, Some(CastSource::Hand(index))) else {
                    continue;
                };
                let threshold_met = state.thresholds_of(player).meets(card.def().thresholds)
                    || crate::catalog::artifacts_avatars::mix_ignores_threshold(state, u.id, card.def());
                let price = CastPrice {
                    available: crate::casting::costs::budget(state, player),
                    base,
                    threshold_met,
                    caster: u.id,
                    offer: Some(CastSource::Hand(index)),
                };
                for victim in &state.units {
                    if ambush_effect(state,card,victim).is_none() {
                        continue;
                    }
                    for at in crate::ecs::geometry::locations(state, victim) {
                        let target = CastTarget::AtMortal {
                            victim: victim.id,
                            at,
                        };
                        let order = PermanentOrder {
                            caster_id: u.id,
                            origin,
                            target,
                            from_hand: true,
                            temporary_copy: false,
                        };
                        if quote_permanent(state, player, card, player, order, Some(price)).is_ok()
                        {
                            out.push(
                                Declaration {
                                    source: CastSource::Hand(index),
                                    caster_id: u.id,
                                    origin,
                                    target,
                                }
                                .action(state, player),
                            );
                        }
                    }
                }
            }
        }
    }
    if state.phase==crate::state::Phase::Main && let Some(&card)=state.players[player as usize].spellbook.last()
        && card.def().card_type==CardType::Magic && !crate::generated_effects::is_combat_spell(card) {
        for caster in state.units.iter().filter(|u|permission::top_reader(state,player,u)){
            offer_magic(state,player,PrivateSpell{caster:caster.id,owner:player,card, lends_spellcaster: false },
                CastSource::SpellbookTop(TopCast::Card(card)),registry,out);
        }
    }
    let casters = minion_cast::hand_casters(state, player);
    if state.phase==crate::state::Phase::Main && let Some(card)=revealed_spellbook_top(state,player)
        && permission::public_sources(state,player,Some(card)).next().is_some() {
        for caster in casters.iter().map(|u|u.id).chain(state.artifacts.iter().filter(|a|artifact_caster(state,player,a.id,card).is_some()).map(|a|a.id)) {
            offer_permanent(state,player,card,CastSource::SpellbookTop(TopCast::Card(card)),caster,out);
        }
    }
    if let Some(dragon) = artifact_top_look(state, player).filter(|&card| minion_cast::is_dragon(card)) {
        for artifact in top_cast_artifacts(state, player) {
            let source = CastSource::SpellbookTop(TopCast::AtArtifact { artifact_id: artifact.id });
            for caster_id in casters.iter().map(|unit| unit.id)
                .chain(state.artifacts.iter().map(|artifact| artifact.id)
                    .filter(|&id| artifact_caster(state, player, id, dragon).is_some()))
            {
                offer_permanent(state, player, dragon, source, caster_id, out);
            }
        }
    }
    let can_copy = can_copy_cemetery_minion(state, player);
    let controlled = state.effective_cemetery_owner(player);
    for (owner, p) in state.players.iter().enumerate() {
        let owner = owner as PlayerId;
        if owner != controlled && (!can_copy || crate::catalog::site_triggers::cemetery_protected_from_opponent(state, owner, player)) {
            continue;
        }
        for (index, &card) in p.cemetery.iter().enumerate() {
            if card.def().cast_type() != CardType::Minion || p.cemetery[..index].contains(&card) {
                continue;
            }
            for caster in &casters {
                if owner == controlled && permission::cemetery_card(card, false) {
                    offer_permanent(
                        state,
                        player,
                        card,
                        CastSource::Cemetery(index),
                        caster.id,
                        out,
                    );
                }
                if can_copy {
                    offer_permanent(
                        state,
                        player,
                        card,
                        CastSource::BanishForCopy { owner, index },
                        caster.id,
                        out,
                    );
                }
            }
        }
    }
    for &index in &state.players[usize::from(1 - player)].plundered_cemetery {
        let Some(card) = state.plundered_spell_at(player, index) else { continue };
        crate::casting::site_spellcaster::offer_plundered(state, player, card, index, registry, out);
        let source = CastSource::Plundered(index);
        for caster_id in casters.iter().map(|unit| unit.id)
            .chain(state.artifacts.iter().map(|artifact| artifact.id)
                .filter(|&id| artifact_caster(state, player, id, card).is_some()))
        {
            if card.def().card_type == CardType::Magic {
                offer_magic(state, player, PrivateSpell { owner: 1 - player, caster: caster_id, card, lends_spellcaster: false }, source, registry, out);
            } else {
                offer_permanent(state, player, card, source, caster_id, out);
            }
        }
    }
    for (index, spell) in state.pith_spells.iter().enumerate() {
        let source = CastSource::Stolen(index);
        match spell.card.def().card_type {
            CardType::Magic if !crate::generated_effects::is_combat_spell(spell.card) => offer_magic(
                state, player, PrivateSpell {
                    owner: spell.owner, caster: spell.imp, card: spell.card,
                    lends_spellcaster: false,
                }, source, registry, out,
            ),
            CardType::Magic => {}
            _ => offer_permanent(state, player, spell.card, source, spell.imp, out),
        }
    }
    for id in visible_casters(state, player) {
        for (index, (_, spell)) in private_spells(state, id).enumerate() {
            let source = CastSource::Private(index);
            if spell.card.def().card_type == CardType::Magic {
                offer_magic(state, player, *spell, source, registry, out);
            } else {
                offer_permanent(state, player, spell.card, source, spell.caster, out);
            }
        }
    }
}

pub(crate) fn alternate_cost_bearers(state: &GameState, player: PlayerId) -> smallvec::SmallVec<[u16; 2]> {
    let mut bearers = smallvec::SmallVec::new();
    for artifact in &state.artifacts {
        let Some(id) = artifact.carried_by else { continue };
        if artifact.card.alternate_minion_cost()
            && !state.artifact_silenced_by_acid_rain(artifact)
            && !bearers.contains(&id)
            && state.unit_index(id).is_some_and(|index| {
                let unit = &state.units[index];
                !unit.marked_for_death && state.can_cast_spells(player, unit)
            })
        {
            bearers.push(id);
        }
    }
    bearers
}

pub(crate) fn offer_alternate_hand(
    state: &GameState,
    player: PlayerId,
    source: CastSource,
    card: CardId,
    bearers: &[u16],
    out: &mut Vec<Action>,
) {
    for &caster_id in bearers {
        let caster = &state.units[state.unit_index(caster_id).expect("spellcaster bearer")];
        for origin in cast_origins(state, caster, card) {
            offer_alternate_from(state, player, source, card, caster_id, origin, out);
        }
    }
}

fn alternate_minion_cost(
    state: &GameState,
    player: PlayerId,
    caster_id: u16,
    card: CardId,
    origin: Option<Loc>,
    source: CastSource,
) -> Option<(usize, u16)> {
    let index = state.unit_index(caster_id)?;
    let private;
    let caster = if matches!(source, CastSource::Private(_)) {
        private = state.units[index].for_private_cast(state, card);
        &private
    } else {
        &state.units[index]
    };
    if card.def().cast_type() != CardType::Minion
        || caster.marked_for_death
        || !state.can_cast_spells(player, caster)
        || !state.permits_cast(caster, card)
        || !state.borne_artifacts(caster).any(|artifact| artifact.card.alternate_minion_cost())
        || !cast_origins(state, caster, card).any(|at| at == origin)
    {
        return None;
    }
    let at = cast_location(state, caster, origin)?;
    let cost = crate::courts::cast_price_with_base(state, player, card.def(), at, Some(caster), 5);
    Some((index, cost.fixed()))
}

fn offer_alternate_from(
    state: &GameState,
    player: PlayerId,
    source: CastSource,
    card: CardId,
    caster_id: u16,
    origin: Option<Loc>,
    out: &mut Vec<Action>,
) {
    if state.next_id == 0 || card.def().cast_type() != CardType::Minion {
        return;
    }
    let terms = Terms::for_cast(state, player, source);
    if let Some((_, cost)) = alternate_minion_cost(state, player, caster_id, card, origin, source)
        && let Some(mana) = crate::casting::costs::budget_after_access(state, player, terms.access)
    {
        let price = CastPrice {
            available: mana,
            base: terms.base(cost),
            threshold_met: true,
            caster: caster_id,
            offer: None,
        };
        offer_permanent_targets(
            state,
            player,
            card,
            PermanentCaster {
                id: caster_id,
                origin,
            },
            true,
            Some(price),
            |target| {
                if source_allows_target(state, player, source, target) {
                    out.push(Action::cast(source, caster_id, origin, target));
                }
            },
        );
    }
}

fn offer_permanent(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    source: CastSource,
    caster_id: u16,
    out: &mut Vec<Action>,
) {
    let unit = state.unit_index(caster_id).map(|index| &state.units[index]);
    let origins = unit.is_none().then_some(None).into_iter()
        .chain(unit.into_iter().flat_map(|unit| cast_origins(state, unit, card)));
    for origin in origins {
        offer_alternate_from(state, player, source, card, caster_id, origin, out);
        offer_permanent_from(state, player, card, source, caster_id, origin, out);
    }
}

fn offer_permanent_from(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    source: CastSource,
    caster_id: u16,
    origin: Option<Loc>,
    out: &mut Vec<Action>,
) {
    let def = card.def();
    let terms = Terms::for_cast(state, player, source);
    let threshold_met = terms.waive_threshold
        || state.thresholds_of(player).meets(def.thresholds)
        || crate::catalog::artifacts_avatars::mix_ignores_threshold(state, caster_id, def);
    if state.next_id == 0 || (!threshold_met && !minion_cast::can_waive_threshold(state, player, card)) {
        return;
    }
    let Some((_, cost)) = caster_cost(state, player, card, caster_id, origin, Some(source)) else {
        return;
    };
    let Some(mana) = crate::casting::costs::budget_after_access(state, player, terms.access) else {
        return;
    };
    let price = CastPrice {
        available: mana,
        base: terms.base(cost),
        threshold_met,
        caster: caster_id,
        offer: Some(source),
    };
    let mut push = |target| {
        if !source_allows_target(state, player, source, target) {
            return;
        }
        out.push(
            Declaration {
                source,
                caster_id,
                origin,
                target,
            }
            .action(state, player),
        )
    };
    offer_permanent_targets(
        state,
        player,
        card,
        PermanentCaster {
            id: caster_id,
            origin,
        },
        false,
        Some(price),
        &mut push,
    );
}

/// A physical spell cast for free still needs threshold. Some destinations
/// explicitly waive this requirement, for example a Dragon at Dragonlord's Lair.
pub(crate) fn offer_free_permanent(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster_id: u16,
    mut add: impl FnMut(Option<Loc>, CastTarget),
) {
    let met = state.thresholds_of(player).meets(card.def().thresholds)
        || crate::catalog::artifacts_avatars::mix_ignores_threshold(state, caster_id, card.def());
    if !met && !minion_cast::can_waive_threshold(state, player, card) {
        return;
    }
    offer_permanent_copy(state, player, card, caster_id, |origin, target| {
        if met || matches!(target, CastTarget::Minion { dest, .. }
            if minion_cast::quote_location(state, player, card, dest, &state.terrain_masks(), 0, false).is_some())
        {
            add(origin, target);
        }
    });
}

/// A copied spell uses the ordinary placement domain with no threshold or casting cost.
pub(crate) fn offer_permanent_copy(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster_id: u16,
    mut add: impl FnMut(Option<Loc>, CastTarget),
) {
    if state.next_id == 0 || state.phase == crate::state::Phase::Over {
        return;
    }
    let unit = state.unit_index(caster_id).map(|index| &state.units[index]);
    let origins = unit.is_none().then_some(None).into_iter()
        .chain(unit.into_iter().flat_map(|unit| cast_origins(state, unit, card)));
    for origin in origins {
        if caster_cost(state, player, card, caster_id, origin, None).is_some() {
            offer_permanent_targets(
                state,
                player,
                card,
                PermanentCaster {
                    id: caster_id,
                    origin,
                },
                false,
                None,
                |target| add(origin, target),
            );
        }
    }
}

fn aura_origin(state: &GameState, caster_id: u16, origin: Option<Loc>) -> Option<Loc> {
    if let Some(slot) = state.unit_index(caster_id) {
        cast_location(state, &state.units[slot], origin)
    } else {
        artifact_location(state, caster_id)
    }
}

struct PermanentCaster {
    id: u16,
    origin: Option<Loc>,
}

fn offer_permanent_targets(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    PermanentCaster {
        id: caster_id,
        origin,
    }: PermanentCaster,
    alternate: bool,
    price: Option<CastPrice>,
    mut push: impl FnMut(CastTarget),
) {
    let affordable = price.is_none_or(|price| price.require(price.priced(state, player, card, price.base, None)).is_ok());
    match card.def().cast_type() {
        CardType::Minion if state.next_id != 0 => {
            let terrain = state.terrain_masks();
            let own_sites = state.site_owner_mask(player);
            let place = summoning_place(state, caster_id);
            let mut offer = |areas, use_mark| {
                minion_cast::for_each_location(areas, |dest| {
                    if place.is_none_or(|at| summoned_at(at, card, dest))
                        && price.is_none_or(|price| price.for_minion(state, player, card, dest, &terrain, use_mark).is_ok())
                    {
                        push(CastTarget::Minion { dest, cost: MinionCost { alternate, use_mark } });
                    }
                });
            };
            offer(minion_cast::locations(state, player, card, own_sites, &terrain), false);
            if price.is_some() {
                offer(minion_cast::marked_locations(state, player, card, own_sites, &terrain), true);
            }
        }
        CardType::Artifact if state.next_id != 0 => {
            let caster = super::artifact::Conjurer { id: caster_id, origin };
            super::artifact::offer(state, player, card, caster, |target| {
                let discounted = || {
                    let price = price?;
                    let at = super::artifact::placement(state, player, card, caster, target)?;
                    let cost = price.priced(state, player, card, price.base, None)
                        .saturating_sub(crate::catalog::permanent_actions::forge_discount(state, card, at.sq, at.region));
                    price.require(cost).ok()
                };
                if affordable || discounted().is_some() {
                    push(target);
                }
            });
        }
        CardType::Aura if affordable => {
            let wrap = state.edges_connected();
            if crate::sites::rules::uses_border_placement(card) {
                let mut sites = state.site_owner_mask(player);
                while sites != 0 {
                    let square = sites.trailing_zeros() as u8;
                    sites &= sites - 1;
                    for direction in CardinalDirection::ALL {
                        let border = Border { square, direction };
                        if crate::sites::rules::border_aura_mask(state, player, border, wrap)
                            .is_some()
                        {
                            push(CastTarget::BorderAura(border));
                        }
                    }
                }
            } else if crate::sites::rules::uses_single_site_placement(card) {
                let from = aura_origin(state, caster_id, origin);
                for anchor_sq in 0..NUM_SQUARES as u8 {
                    if crate::catalog::site_modifiers::single_square_aura_allowed(state, card, anchor_sq, from) {
                        push(CastTarget::Aura { anchor_sq });
                    }
                }
            } else {
                for anchor_sq in 0..NUM_SQUARES as u8 {
                    if crate::effects::valid_aura_anchor(anchor_sq, wrap) {
                        push(CastTarget::Aura { anchor_sq });
                    }
                }
            }
        }
        _ => {}
    }
}

fn caster_cost(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster_id: u16,
    origin: Option<Loc>,
    source: Option<CastSource>,
) -> Option<(Option<usize>, u16)> {
    if let Some(index) = state.unit_index(caster_id) {
        return minion_cast::cast_cost_at(state, player, card, &state.units[index], origin, source)
            .map(|cost| (Some(index), cost));
    }
    let artifact = artifact_caster(state, player, caster_id, card)?;
    let at = Loc {
        sq: artifact.sq,
        region: artifact.region,
    };
    if origin.is_some_and(|origin| origin != at) {
        return None;
    }
    let normal = crate::courts::cast_cost(state, player, card.def(), Some(at));
    let cost = crate::casting::costs::alternative_price(state, player, card, source, normal);
    Some((None, cost))
}

/// The only place where this caster may summon. An Omphalos has one, animated or not.
pub(crate) fn summoning_place(state: &GameState, caster: u16) -> Option<Loc> {
    match state.unit_index(caster).map(|index| &state.units[index]) {
        Some(unit) => (omphalos_elements(unit.card) != 0).then_some(Loc { sq: unit.sq, region: unit.region }),
        None => artifact_location(state, caster),
    }
}

/// Whether a minion summoned to `dest` is at the artifact with any of its squares.
fn summoned_at_artifact(state: &GameState, id: u16, card: CardId, dest: Loc) -> bool {
    artifact_location(state, id).is_some_and(|at| summoned_at(at, card, dest))
}

pub(crate) fn summoned_at(at: Loc, card: CardId, dest: Loc) -> bool {
    at.region == dest.region
        && crate::ecs::geometry::square_mask(crate::ecs::geometry::Footprint::for_entry(card), dest.sq) & bit(at.sq) != 0
}

fn artifact_location(state: &GameState, id: u16) -> Option<Loc> {
    state
        .artifact_source(id)
        .map(|artifact| Loc {
            sq: artifact.sq,
            region: artifact.region,
        })
}

pub(crate) fn offer_magic<R: ScriptRegistry>(
    state: &GameState,
    player: PlayerId,
    spell: PrivateSpell,
    source: CastSource,
    registry: &R,
    out: &mut Vec<Action>,
) {
    let payment = magic_payment(source);
    // A Spirit has no text, so it asks for nothing more.
    let declarable = crate::casting::costs::declarable(state, player, spell.card, source.hand_slot(), Some(spell.caster));
    magic_declarations(state, player, spell, payment, registry, |origin, target| {
        if !declarable && !matches!(target, CastTarget::Spirit { .. }) {
            return;
        }
        out.push(Declaration {
            source,
            caster_id: spell.caster,
            origin,
            target,
        }.action(state, player));
    });
}

pub(crate) fn offer_magic_copy<R: ScriptRegistry>(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster: u16,
    index: u8,
    registry: &R,
    out: &mut Vec<Action>,
) {
    let spell = PrivateSpell { caster, owner: player, card, lends_spellcaster: false };
    magic_declarations(state, player, spell, MagicPayment::PaidCopy, registry, |origin, target| {
        out.push(Action::CastCopiedMagic { index, caster_id: caster, origin, target });
    });
}

fn magic_payment(source: CastSource) -> MagicPayment {
    match source {
        CastSource::Private(_) => MagicPayment::Private,
        CastSource::Cemetery(_) => MagicPayment::Cemetery,
        CastSource::Document { .. } => MagicPayment::Document,
        CastSource::Plundered(_) => MagicPayment::Plundered,
        _ => MagicPayment::Physical,
    }
}

pub(crate) fn magic_declarations<R: ScriptRegistry>(
    state: &GameState,
    player: PlayerId,
    spell: PrivateSpell,
    payment: MagicPayment,
    registry: &R,
    mut offer: impl FnMut(Option<Loc>, CastTarget),
) {
    // Only a spell cast for free needs no way to pay its additional costs, wherever it comes from.
    if !payment.is_free() && !crate::casting::costs::declarable(state, player, spell.card, None, Some(spell.caster)) {
        return;
    }
    let caster = if let Some(index) = state.unit_index(spell.caster) {
        state.units[index]
    } else if let Some(artifact) = artifact_caster(state, player, spell.caster, spell.card) {
        caster_at_artifact(state, player, artifact)
    } else {
        return;
    };
    for origin in cast_origins(state, &caster, spell.card) {
        let mut push = |target| {
            let Some(mut request) = crate::unit_magic::MagicRequest::from_cast_target(spell.caster, target) else { return };
            request.origin = origin;
            let Ok(cast) = PreparedMagic::prepare(state, player, spell.card, request, payment) else { return };
            if cast.check_dispel(state, spell.owner, registry).is_ok() {
                offer(origin, target);
            }
        };
        let caster = if let Some(at) = origin {
            crate::state::Unit { sq: at.sq, region: at.region, footprint: None, ..caster }
        } else {
            caster
        };
        offer_magic_targets(
            state, player, spell, &caster,
            payment.is_free(), &mut push,
        );
    }
}

fn offer_magic_targets(
    state: &GameState,
    player: PlayerId,
    spell: PrivateSpell,
    caster: &crate::state::Unit,
    free_copy: bool,
    mut push: impl FnMut(CastTarget),
) {
    if crate::catalog::area_effects::has_ordered_sites(spell.card) {
        if crate::casting::costs::extra(spell.card).is_some_and(|extra|!extra.choices(state,caster,spell.card,None,&[]).is_empty()) {
            push(CastTarget::Magic { target_sq: None, target_unit: None });
        }
        return;
    }
    let spec = crate::catalog::magic::target_spec(spell.card);
    if spec == crate::effects::TargetSpec::Swap {
        crate::catalog::swap::offer(
            spell.card, state,
            spell.caster,
            player,
            Loc { sq: caster.sq, region: caster.region },
            &mut push,
        );
    } else if spec == crate::effects::TargetSpec::Displace {
        crate::engine::DisplaceTarget::choices(
            spell.card, state,
            spell.caster,
            player,
            Loc { sq: caster.sq, region: caster.region },
            |target| push(CastTarget::Displace(target)),
        );
    } else if crate::generated_effects::declares_x(spell.card) {
        let max_x = if free_copy {
            Some(0)
        } else {
            let at = Loc { sq: caster.sq, region: caster.region };
            crate::courts::cast_price(state, player, spell.card.def(), at, Some(caster))
                .max_variable(state.available_mana(player))
        };
        if let Some(max_x) = max_x {
            for x in 0..=max_x {
                push(CastTarget::MagicWithX { x });
            }
        }
    } else if spec.geometry_is_immediate(state, caster, spell.card) {
        crate::movement::spell::offer(state, player, spec, state.terrain_masks(), |target| {
            push(CastTarget::Movement(target));
        });
    } else {
        let offer = |target_sq, target_unit| {
            push(CastTarget::Magic {
                target_sq,
                target_unit,
            })
        };
        crate::actions::magic_targets_at_origin(state, caster, spell.card, offer);
    }
}

/// The card, source, caster and placement a permanent-cast action declares.
pub(crate) fn declared_cast(
    state: &GameState,
    player: PlayerId,
    action: Action,
) -> Option<(CardId, CastSource, u16, CastTarget)> {
    let declaration = Declaration::from_action(state, player, action);
    let (card, _) = declaration.card(state, player).ok()?;
    Some((card, declaration.source, declaration.caster_id, declaration.target))
}

pub(crate) fn cast<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), ActionError> {
    let declaration = Declaration::from_action(state, player, action);
    if let CastTarget::Spirit { dest, x } = declaration.target {
        if !matches!(declaration.source, CastSource::Hand(_)) {
            return Err(ActionError::RuleViolation("Animist can only cast a Spirit from hand"));
        }
        let (card, owner) = declaration.card(state, player)?;
        let (entry, cost) = crate::catalog::animist::quote(
            state, player, card, declaration.caster_id, declaration.origin, dest, x,
        )?;
        declaration.remove_card(state, player);
        state.record_mana_spent(player, cost);
        let paid = Paid::Minion(entry, card, owner, dest, true, false);
        commit_permanent::<TRACE, R>(state, player, card, declaration.caster_id, paid, registry, trace);
        return Ok(());
    }
    let terms = Terms::for_cast(state, player, declaration.source);
    let (card, owner) = declaration.card(state, player)?;
    let def = card.def();
    if let Some(mut request) =
        crate::unit_magic::MagicRequest::from_cast_target(declaration.caster_id, declaration.target)
    {
        request.origin = declaration.origin;
        let physical = match declaration.source {
            CastSource::Hand(index) => state.players[usize::from(player)].hand[index],
            _ => card,
        };
        let cast = PreparedMagic::prepare(state, player, card, request, magic_payment(declaration.source))?
            .paid_with(physical);
        cast.reserve_cemetery(state, owner, registry)?;
        declaration.remove_card(state, player);
        let cost = cast.cost_as_played();
        cast.cast::<TRACE, R>(state, owner, registry, trace);
        crate::catalog::equipment_rules::record_bearer_magic_cast(state, declaration.caster_id);
        crate::catalog::equipment_rules::level_artifacts_at_cost(state, player, cost);
        return Ok(());
    }

    let cost_choice = declaration.target.minion_cost();
    let threshold_met = cost_choice.alternate || terms.waive_threshold
        || state.thresholds_of(player).meets(def.thresholds)
        || crate::catalog::artifacts_avatars::mix_ignores_threshold(state, declaration.caster_id, def);
    if !threshold_met && !minion_cast::can_waive_threshold(state, player, card) {
        return Err(ActionError::InsufficientResources("threshold not met"));
    }
    let placed = match declaration.target {
        CastTarget::AtMortal { at, .. } | CastTarget::Minion { dest: at, .. } | CastTarget::Artifact(at) => Some(at),
        _ => None,
    };
    crate::casting::costs::validate(state, player, card, declaration.caster_id, placed, None)?;
    let (_, cost) = if cost_choice.alternate {
        alternate_minion_cost(state, player, declaration.caster_id, card, declaration.origin, declaration.source)
            .map(|(caster, cost)| (Some(caster), cost))
            .ok_or("alternate minion cost unavailable")?
    } else {
        let error = if def.cast_type() == CardType::Minion { "illegal minion caster" } else { "illegal spellcaster" };
        caster_cost(state, player, card, declaration.caster_id, declaration.origin, Some(declaration.source)).ok_or(error)?
    };
    let access = terms.access.max(crate::casting::costs::declared_access(state, card));
    let price = CastPrice {
        available: crate::casting::costs::budget_after_access(state, player, access)
            .ok_or(ActionError::InsufficientResources("not enough mana for access"))?,
        base: terms.base(cost),
        threshold_met,
        caster: declaration.caster_id,
        offer: None,
    };
    let order = PermanentOrder {
        caster_id: declaration.caster_id,
        origin: declaration.origin,
        target: declaration.target,
        from_hand: matches!(declaration.source, CastSource::Hand(_)),
        temporary_copy: matches!(declaration.source, CastSource::BanishForCopy { .. }),
    };
    let (mut paid, quote) = quote_permanent(state, player, card, owner, order, Some(price))?;
    if let CastSource::Document { .. } = declaration.source {
        if cost_choice.alternate { return Err(ActionError::RuleViolation("cannot combine document permissions")); }
        let Paid::Minion(ref mut entry, ..) = paid else {return Err(ActionError::RuleViolation("expected a minion"))};
        *entry = entry.with_cast_effect(state, crate::summon::CastEffect::Undead)?;
    }
    if let Paid::Minion(_, _, _, dest, ..) = paid {
        crate::catalog::special_actions::note_minion_cast(state, player, card, dest);
    }
    declaration.remove_card(state, player);
    state.record_mana_spent(player, access);
    quote.pay_cast(state, player, card);
    if cost_choice.use_mark {
        state.harbinger_used_turn[usize::from(player)] = Some(state.turn);
    }
    // Toolbox and Silver Bullet finish granting the cast when the minion
    // is paid for. Its Genesis can see the sacrificed artifact.
    if matches!(declaration.source, CastSource::Private(_))
        && matches!(paid, Paid::Minion(..))
        && crate::catalog::collection_access::collection_grant(
            state,
            declaration.caster_id,
            Some(card),
        )
    {
        crate::artifact_activation::finish_sacrifices(state);
    }
    commit_permanent::<TRACE, R>(state, player, card, declaration.caster_id, paid, registry, trace);
    Ok(())
}

/// A declared permanent spell copy, validated before consuming its caller's prompt.
pub(crate) struct PreparedPermanentCopy {
    paid: Paid,
    quote: minion_cast::LocationQuote,
    card: CardId,
    player: PlayerId,
    caster_id: u16,
}

impl PreparedPermanentCopy {
    pub(crate) fn cast<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        self.quote.pay(state, self.player);
        commit_permanent::<TRACE, R>(state, self.player, self.card, self.caster_id, self.paid, registry, trace);
    }
}

pub(crate) fn quote_permanent_copy(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster_id: u16,
    origin: Option<Loc>,
    target: CastTarget,
) -> Result<PreparedPermanentCopy, &'static str> {
    // A spell copy has no claim on the archived card that supplied its text.
    let mut offered = false;
    offer_permanent_copy(state, player, card, caster_id, |at, destination| {
        offered |= at == origin && destination == target;
    });
    if !offered {
        return Err("illegal copied permanent destination");
    }
    let mut plan = prepare_unpaid_permanent(state, player, card, caster_id, origin, target, false)?;
    plan.paid = plan.paid.as_copied_token();
    Ok(plan)
}

pub(crate) fn quote_free_permanent(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster_id: u16,
    origin: Option<Loc>,
    target: CastTarget,
    from_hand: bool,
) -> Result<PreparedPermanentCopy, &'static str> {
    let mut offered = false;
    offer_free_permanent(state, player, card, caster_id, |at, destination| {
        offered |= at == origin && destination == target;
    });
    if !offered {
        return Err("illegal free permanent destination");
    }
    prepare_unpaid_permanent(state, player, card, caster_id, origin, target, from_hand)
}

fn prepare_unpaid_permanent(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    caster_id: u16,
    origin: Option<Loc>,
    target: CastTarget,
    from_hand: bool,
) -> Result<PreparedPermanentCopy, &'static str> {
    caster_cost(state, player, card, caster_id, origin, None)
        .ok_or("illegal copied permanent caster")?;
    let order = PermanentOrder {
        caster_id,
        origin,
        target,
        from_hand,
        temporary_copy: false,
    };
    let (paid, quote) = quote_permanent(state, player, card, player, order, None)?;
    Ok(PreparedPermanentCopy {
        paid,
        quote,
        card,
        player,
        caster_id,
    })
}

fn commit_permanent<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    card: CardId,
    caster_id: u16,
    paid: Paid,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    // Paying a banish cost can compact the unit list, including the caster.
    let caster = state.unit_index(caster_id);
    crate::courts::record_spell_cast(state, player, card, caster);
    crate::casting::reactions::permanent::<TRACE, R>(state, player, caster_id, card, paid, registry, trace);
}

#[derive(Clone, Copy)]
struct PermanentOrder {
    caster_id: u16,
    origin: Option<Loc>,
    target: CastTarget,
    from_hand: bool,
    temporary_copy: bool,
}

#[derive(Clone, Copy)]
struct CastPrice {
    available: u16,
    base: u16,
    threshold_met: bool,
    caster: u16,
    /// The source being priced for a prospective declaration. A committed
    /// price uses the active declaration and has no prospective source.
    offer: Option<CastSource>,
}

impl CastPrice {
    fn for_minion(
        self,
        state: &GameState,
        player: PlayerId,
        card: CardId,
        dest: Loc,
        terrain: &crate::grid::TerrainMasks,
        use_mark: bool,
    ) -> Result<minion_cast::LocationQuote, &'static str> {
        let mut quote = minion_cast::quote_location(
            state, player, card, dest, terrain, self.base, self.threshold_met,
        ).ok_or("threshold not met")?;
        let discount = if use_mark { minion_cast::marked_cast_discount(state, player) } else { 0 };
        quote.cost = self.require(self.priced(state, player, card, quote.cost.saturating_sub(discount), Some(dest)))?;
        Ok(quote)
    }

    fn priced(self, state: &GameState, player: PlayerId, card: CardId, cost: u16, dest: Option<Loc>) -> u16 {
        crate::casting::costs::priced(state, player, card, cost, self.caster, dest, self.offer)
    }

    fn require(self, base: u16) -> Result<u16, &'static str> {
        (self.available >= base).then_some(base).ok_or("not enough mana")
    }
}

fn quote_permanent(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    owner: PlayerId,
    order: PermanentOrder,
    price: Option<CastPrice>,
) -> Result<(Paid, minion_cast::LocationQuote), &'static str> {
    match (card.def().cast_type(), order.target) {
        (CardType::Minion, CastTarget::Minion { dest, .. } | CastTarget::AtMortal {at:dest,..}) => {
            if usize::from(dest.sq) >= NUM_SQUARES {
                return Err("invalid summoning square");
            }
            let terrain = state.terrain_masks();
            let own_sites = state.site_owner_mask(player);
            let locations = if order.target.minion_cost().use_mark {
                minion_cast::marked_locations(state, player, card, own_sites, &terrain)
            } else {
                minion_cast::locations(state, player, card, own_sites, &terrain)
            };
            let victim = if let CastTarget::AtMortal {victim,..}=order.target {
                let u=&state.units[state.unit_index(victim).ok_or("no victim")?];
                if !order.from_hand
                    || !crate::ecs::geometry::occupies(state,u,dest)
                    || !minion_cast::summon_allowed(state,player,card,dest,&terrain) {
                    return Err("invalid Mortal location")
                }
                Some(ambush_effect(state,card,u).ok_or("invalid Mortal")?)
            } else { None };
            if (victim.is_none() && locations[dest.region as usize] & bit(dest.sq) == 0)
                || !summoning_place(state, order.caster_id).is_none_or(|at| summoned_at(at, card, dest))
            {
                return Err("illegal summoning location");
            }
            let price = price.unwrap_or(CastPrice { available: 0, base: 0, threshold_met: true, caster: 0, offer: None });
            let quote = price.for_minion(state, player, card, dest, &terrain, order.target.minion_cost().use_mark)?;
            if state.next_id == 0 {
                return Err("entity IDs exhausted");
            }
            let entry_owner = if order.temporary_copy { player } else { owner };
            let form = crate::casting::costs::copy_form(state, card);
            let entry = MinionEntry::prepare_copy(state, card, entry_owner, player, dest, form, None)
                .map_err(|_| "invalid minion entry")?;
            let entry=if let Some(id)=victim {
                entry.with_cast_effect(state,id)?
            } else {entry};
            Ok((Paid::Minion(entry, card, owner, dest, order.from_hand, order.temporary_copy), quote))
        }
        (CardType::Artifact, _) => {
            let caster = super::artifact::Conjurer { id: order.caster_id, origin: order.origin };
            let super::artifact::Placement { sq, region, carried_by, facing } =
                super::artifact::placement(state, player, card, caster, order.target)
                    .ok_or("illegal artifact placement")?;
            let cost = price.map_or(Ok(0), |price| {
                price.require(
                    price.priced(state, player, card, price.base, None)
                        .saturating_sub(crate::catalog::permanent_actions::forge_discount(state, card, sq, region)),
                )
            })?;
            if state.next_id == 0 {
                return Err("entity IDs exhausted");
            }
            let entry = SpawnPlan::prepare(
                state,
                NewEntity::Artifact(Artifact {
                    id: 0,
                    card,
                    owner,
                    controller: player,
                    sq,
                    region,
                    carried_by,
                    facing,
                    tapped: false,
                }),
            )
            .map_err(|_| "invalid artifact entry")?;
            Ok((Paid::Artifact(entry, card, sq, region), minion_cast::LocationQuote::plain(cost)))
        }
        (CardType::Aura, _) => {
            let wrap = state.edges_connected();
            let (anchor_sq, mask, border) = if crate::sites::rules::uses_border_placement(card) {
                let CastTarget::BorderAura(border) = order.target else {
                    return Err("illegal aura placement");
                };
                (
                    border.square,
                    crate::sites::rules::border_aura_mask(state, player, border, wrap)
                        .ok_or("wall requires a border of a site you control")?,
                    Some(border),
                )
            } else if crate::sites::rules::uses_single_site_placement(card) {
                let CastTarget::Aura { anchor_sq } = order.target else {
                    return Err("illegal aura placement");
                };
                let from = aura_origin(state, order.caster_id, order.origin);
                if !crate::catalog::site_modifiers::single_square_aura_allowed(state, card, anchor_sq, from) {
                    return Err("aura requires a legal site");
                }
                (anchor_sq, crate::grid::bit(anchor_sq), None)
            } else {
                let CastTarget::Aura { anchor_sq } = order.target else {
                    return Err("illegal aura placement");
                };
                if !crate::effects::valid_aura_anchor(anchor_sq, wrap) {
                    return Err("illegal aura placement");
                }
                (anchor_sq, aura_mask_2x2(anchor_sq, wrap), None)
            };
            let cost = price.map_or(Ok(0), |price| price.require(price.priced(state, player, card, price.base, None)))?;
            if state.next_id == 0 {
                return Err("entity IDs exhausted");
            }
            let entry = SpawnPlan::prepare(
                state,
                NewEntity::Aura(Aura {
                    animation: None,
                    copied_from: None,
                    mesmerism: None,
                    id: 0,
                    card,
                    owner,
                    controller: player,
                    sq_mask: mask,
                    entered_turn: state.turn,
                    entered_at: state.next_effect_timestamp,
                    border,
                }),
            )
            .map_err(|_| "invalid aura entry")?;
            Ok((Paid::Aura(entry, card, anchor_sq, mask), minion_cast::LocationQuote::plain(cost)))
        }
        _ => Err("spell type does not match its placement"),
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum Paid {
    Minion(MinionEntry, CardId, PlayerId, Loc, bool, bool),
    Artifact(SpawnPlan, CardId, u8, Region),
    Aura(SpawnPlan, CardId, u8, u32),
}

impl Paid {
    fn as_copied_token(self) -> Self {
        match self {
            Self::Minion(entry, card, owner, dest, from_hand, copy) => {
                Self::Minion(entry.as_copied_token(), card, owner, dest, from_hand, copy)
            }
            Self::Artifact(entry, card, sq, region) => {
                Self::Artifact(entry.as_copied_token(), card, sq, region)
            }
            Self::Aura(entry, card, sq, mask) => {
                Self::Aura(entry.as_copied_token(), card, sq, mask)
            }
        }
    }

    fn is_copied_token(self) -> bool {
        match self {
            Self::Minion(entry, ..) => entry.is_copied_token(),
            Self::Artifact(entry, ..) | Self::Aura(entry, ..) => entry.is_copied_token(),
        }
    }

    pub(crate) fn sylvan_sites(self) -> u32 {
        match self {
            Self::Minion(entry, ..) => entry.sylvan_sites(),
            _ => 0,
        }
    }

    pub(crate) fn resolve_after_reactions<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        player: PlayerId,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        // A response can consume IDs or remove the bearer before this card enters.
        let renewed = match self {
            Self::Minion(entry, card, owner, dest, from_hand, copy) => {
                let entry_owner = if copy { player } else { owner };
                let plan = if entry.offering().is_some() || entry.has_cast_effect() {
                    entry.renew(state).ok_or(crate::ecs::lifecycle::SpawnFault::Capacity)
                } else if let Some(power) = entry.animist_spirit_power() {
                    MinionEntry::prepare_spirit(state, card, entry_owner, player, dest, power)
                } else {
                    MinionEntry::prepare_copy(state, card, entry_owner, player, dest, entry.copy_form(), None)
                };
                plan.ok().map(|entry| Self::Minion(entry, card, owner, dest, from_hand, copy))
            }
            Self::Artifact(entry, card, _, _) => {
                let NewEntity::Artifact(mut row) = entry.entry() else { unreachable!("artifact plan") };
                if let Some(bearer) = row.carried_by {
                    let Some(index) = state.unit_index(bearer) else {
                        return self.cancel(state);
                    };
                    let unit = &state.units[index];
                    if !crate::ecs::geometry::holds_artifact(state, unit, (row.sq, row.region)) {
                        row.sq = unit.sq;
                        row.region = unit.region;
                    }
                }
                SpawnPlan::prepare(state, NewEntity::Artifact(row)).ok()
                    .map(|entry| Self::Artifact(entry, card, row.sq, row.region))
            }
            Self::Aura(entry, card, anchor, mask) => {
                SpawnPlan::prepare(state, entry.entry()).ok()
                    .map(|entry| Self::Aura(entry, card, anchor, mask))
            }
        };
        if let Some(renewed) = renewed {
            let renewed = if self.is_copied_token() { renewed.as_copied_token() } else { renewed };
            renewed.resolve::<TRACE, R>(state, player, registry, trace);
        } else {
            self.cancel(state);
        }
    }

    pub(crate) fn cancel(self, state: &mut GameState) {
        if self.is_copied_token() {
            return;
        }
        let (card, owner) = match self {
            Self::Minion(_, _, _, _, _, true) => return,
            Self::Minion(_, card, owner, ..) => (card, owner),
            Self::Artifact(entry, card, ..) => {
                let NewEntity::Artifact(row) = entry.entry() else { unreachable!("artifact plan") };
                (card, row.owner)
            }
            Self::Aura(entry, card, ..) => {
                let NewEntity::Aura(row) = entry.entry() else { unreachable!("aura plan") };
                (card, row.owner)
            }
        };
        if !card.def().is_token {
            state.put_in_cemetery(owner, card);
        }
    }

    pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        player: PlayerId,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        match self {
            Self::Minion(entry, card, owner, dest, from_hand, copy) => {
                let entry_owner = if copy { player } else { owner };
                // Cast triggers can change the realm between payment and entry.
                let blocked = !from_hand && entry.blocked(state);
                if !blocked
                    && crate::ecs::identity::offer_entry_copy(
                        state, card, entry_owner, player, dest, from_hand, entry.is_copied_token(), copy,
                    )
                {
                    return;
                }
                let replace_avatar = card.replaces_avatar_on_cast();
                if let Some(id) = entry.enter_cast(state, blocked, copy, replace_avatar) {
                    if let Some(ally) = entry.offering() {
                        let mut batch = crate::summon::EntryBatch::default();
                        batch.push(id);
                        batch.banish_after_entry(ally);
                        batch.resume::<TRACE, R>(state, registry, trace);
                    } else {
                        crate::summon::finish_cast_entry::<TRACE, R>(state, id, copy && !replace_avatar, registry, trace);
                    }
                    // A Spirit's power is what its spell cost, which for a magic with X is known only here.
                    let cost = crate::catalog::equipment_rules::printed_cost(card)
                        .or_else(|| entry.animist_spirit_power()?.try_into().ok());
                    if let Some(cost) = cost {
                        crate::catalog::equipment_rules::level_artifacts_at_cost(state, player, cost);
                    }
                }
            }
            Self::Artifact(entry, _, sq, region) => {
                let card = entry.entry().card();
                let entry = if crate::catalog::equipment_rules::targets_enemy_bearer(card)
                    && let NewEntity::Artifact(artifact) = entry.entry()
                    && let Some(slot) = artifact.carried_by.and_then(|id| state.unit_index(id))
                    && crate::effects::unit_ward_blocks(&mut state.units[slot], player)
                {
                    entry.without_bearer()
                } else {
                    entry
                };
                crate::casting::artifact::enter::<TRACE, R>(
                    state, entry, Loc { sq, region }, false, registry, trace,
                );
                crate::catalog::equipment_rules::level_artifacts_matching_cost(state, player, card);
            }
            Self::Aura(entry, card, anchor_sq, mask) => {
                let entered_at = state.effect_timestamp();
                let reactions = aura_entry_reactions(state, player, card, mask, entered_at);
                entry.commit(state);
                state.refresh_ongoing_effects();
                crate::sites::rules::resolve_vindictive::<TRACE>(
                    state, player, &reactions, 1, HookKind::SiteModified, trace,
                );
                finish_aura::<TRACE, R>(state, player, card, anchor_sq, mask, registry, trace);
                crate::catalog::equipment_rules::level_artifacts_matching_cost(state, player, card);
            }
        }
    }
}

pub(crate) fn aura_entry_reactions(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    mask: u32,
    entered_at: u32,
) -> StackVec<(crate::state::Site, i16), NUM_SQUARES> {
    if let Some(rule) = card.water_aura_rule() {
        let changed = crate::sites::rules::water_aura_sites_for_rule(state, mask, rule, entered_at);
        crate::sites::rules::vindictive_reactions(state, player, changed)
    } else if matches!(card.area_silence(), Some(crate::generated_rule_permissions::AreaSilence::Affected { sites: true, .. })) {
        crate::sites::rules::silence_reactions(state, player, mask)
    } else {
        StackVec::new()
    }
}

pub(crate) fn finish_aura<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    card: CardId,
    anchor_sq: u8,
    mask: u32,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let ctx = EffectCtx {
        source_card: card,
        source_unit: None,
        controller: player,
        sq: anchor_sq,
        region: Region::Surface,
        target_unit: None,
        target_sq: Some(anchor_sq),
    };
    if card.terrain_rule() == Some(crate::generated_rule_permissions::TerrainRule::BurrowSpiritOrUndeadOnLand) {
        crate::catalog::site_modifiers::rest_in_peace_burrow(state, |_| true);
        check_state_based_with::<TRACE, R>(state, registry, trace);
        return;
    }
    if card.terrain_rule() == Some(crate::generated_rule_permissions::TerrainRule::PlayAtlasTopAndDoubleIncome) {
        crate::catalog::terraform::sow::<TRACE, R>(state, player, anchor_sq, registry, trace);
        return;
    }
    if card.water_aura_rule() == Some(crate::sites::rules::WaterAuraRule::AtlanteanFate) {
        let water = state.terrain_masks().water & mask;
        crate::movement::subsurface::occupants::<TRACE>(state, player, water, Region::Underwater, Default::default(), trace);
        if TRACE {
            trace.push(TraceHit { card, controller: player, hook_kind: HookKind::Genesis });
        }
    }
    fire_genesis::<TRACE, R>(state, &ctx, registry, trace);
    check_state_based_with::<TRACE, R>(state, registry, trace);
}

#[cfg(test)]
mod copy_tests;
