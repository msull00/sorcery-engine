//! Changes to a card's effective form and realm type.

use crate::cards::{CardId, CardType, Keywords, Thresholds};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry::{self, Footprint, fits, holds_artifact, locations, occupied_squares, portion_location, regions_at, square_mask};
use crate::ecs::lifecycle::{ArtifactTransform, NewEntity, SpawnPlan};
use crate::effects::{ScriptRegistry, TraceHit};
use crate::engine::{Action, check_state_based_with};
use crate::grid::{Loc, NUM_SQUARES, Region, bit, nearby_mask};
use crate::state::{GameState, Phase, PlayerId, Site};
use crate::summon::{EffectCopy, EffectEntries, EffectEntry, EntryBatch, MinionEntry, entry_unit};

/// A replacement card takes over the occurrence, including its marks and cargo.
/// The former physical card leaves the realm without entering a death wave.
pub(crate) fn transform_minion(state: &mut GameState, player: PlayerId, id: u16, form: CardId) {
    begin_transform(state, TransformLocation { player, id, form, new_owner: None });
}

/// A physical form contributed from the player's pile, hand or collection
/// belongs to that player. The old owner still receives the banished card.
pub(crate) fn transform_from_zone(state: &mut GameState, player: PlayerId, id: u16, form: CardId) {
    begin_transform(state, TransformLocation { player, id, form, new_owner: Some(player) });
}

fn begin_transform(state: &mut GameState, transform: TransformLocation) {
    let TransformLocation { id, form, .. } = transform;
    let Some(index) = state.unit_index(id) else {
        return;
    };
    let old = state.units[index];
    if old.is_avatar
        || old.marked_for_death
        || state.unit_cannot_be_modified(&old)
        || form.def().cast_type() != CardType::Minion
    {
        return;
    }

    let anchors = transform_anchors(state, &old, form);
    if anchors.len() > 1 {
        state.transform_location = Some(TransformDecision {
            choice: AccessPrompt::new(state, transform),
            program: None,
        });
        return;
    }
    commit_transform(
        state,
        index,
        transform,
        anchors[0],
    );
}

/// Where the new form's anchor can go so that it keeps one of the old form's
/// locations. The controller of the transformation chooses among them.
fn transform_anchors(state: &GameState, old: &crate::state::Unit, form: CardId) -> Vec<Loc> {
    let at = Loc { sq: old.sq, region: old.region };
    let shape = Footprint::for_entry(form);
    let anchor = |sq| portion_location(sq, at, state.terrain_masks());
    match shape {
        None => locations(state, old).collect(),
        Some(Footprint::OuterRing | Footprint::EveryLocation) => vec![anchor(0)],
        Some(Footprint::TwoByTwo) if old.footprint != shape => {
            let wrap = state.edges_connected();
            let held = occupied_squares(old);
            (0..NUM_SQUARES as u8)
                .filter(|&sq| fits(sq, shape, wrap) && square_mask(shape, sq) & held != 0)
                .map(anchor)
                .collect()
        }
        Some(_) => vec![at],
    }
}

fn commit_transform(state: &mut GameState, index: usize, transform: TransformLocation, dest: Loc) {
    let TransformLocation { form, new_owner, .. } = transform;
    let old = state.units[index];
    let physical = old.physical_card();
    // Megamoeba occupies all locations it has ever occupied, and transforming keeps the same minion.
    let mut occupied = [0; 2];
    for at in geometry::locations(state, &old).filter(|&at| at != dest) {
        occupied[usize::from(!matches!(at.region, Region::Surface | Region::Void))] |= bit(at.sq);
    }
    let old_is_token = state.unit_is_token(&old);
    crate::ecs::forms::remove_aura_form(state, old.id);
    state.forget_copied_token(old.id);
    if !old_is_token {
        state.players[usize::from(old.owner)]
            .banished
            .push(physical);
    }
    state.stitches.remove(old.id);
    let unit = &mut state.units[index];
    // Recompute the held site effect against the new form. The previous
    // form's derived disable must not hide the new form's site protection.
    if unit.brook_holds.is_some() {
        unit.location_disabled = false;
    }
    unit.card = form;
    unit.owner = new_owner.unwrap_or(old.owner);
    unit.animist_spirit_power = None;
    unit.copied_from = None;
    unit.twin_of = None;
    unit.inherited = None;
    unit.cast_effect = None;
    unit.footprint = Footprint::for_entry(form);
    if let Some(Footprint::Expanding { .. }) = unit.footprint
        && geometry::expands(unit)
    {
        unit.footprint = Some(Footprint::Expanding { above: occupied[0], below: occupied[1] });
    }
    unit.sq = dest.sq;
    unit.region = dest.region;
    if (old.sq, old.region) != (dest.sq, dest.region) || old.footprint != unit.footprint {
        // A change of shape is not movement. Whatever no longer shares a
        // location with the new form stays where it was.
        let after = *unit;
        crate::ecs::relocate::detach_separated_units(state);
        crate::catalog::cage::release_separated(state, None);
        for slot in 0..state.artifacts.len() {
            let item = state.artifacts[slot];
            if item.carried_by == Some(old.id) && !holds_artifact(state, &after, (item.sq, item.region)) {
                state.artifacts[slot].carried_by = None;
            }
        }
    }
    state.refresh_ongoing_effects();
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct TransformLocation {
    player: PlayerId,
    id: u16,
    form: CardId,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    new_owner: Option<PlayerId>,
}

impl AccessPayload for TransformLocation {
    fn player(self) -> PlayerId {
        self.player
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if player == self.player
            && let Some(index) = state.unit_index(self.id)
        {
            for dest in transform_anchors(state, &state.units[index], self.form) {
                offer(Action::ChooseDestination { dest });
            }
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct TransformDecision {
    pub(crate) choice: AccessPrompt<TransformLocation>,
    pub(crate) program: Option<Box<crate::ecs::program::ProgramFrame>>,
}

pub(crate) fn respond_transform<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let Action::ChooseDestination { dest } = action else {
        return Err("choose a location for the transformed minion");
    };
    let pending = state
        .transform_location
        .as_mut()
        .ok_or("no transformation pending")?;
    let transform = pending.choice.payload();
    let index = state
        .unit_index(transform.id)
        .ok_or("missing transformation target")?;
    if !transform_anchors(state, &state.units[index], transform.form).contains(&dest) {
        return Err("invalid transformation location");
    }
    let pending = state
        .transform_location
        .take()
        .expect("checked transformation");
    let mut choice = Some(pending.choice);
    if let Err(error) =
        AccessPrompt::complete(&mut choice, player, action, "invalid transformation choice")
    {
        state.transform_location = Some(TransformDecision {
            choice: choice.expect("refused transformation choice"),
            program: pending.program,
        });
        return Err(error);
    }
    commit_transform(state, index, transform, dest);
    check_state_based_with::<TRACE, R>(state, registry, trace);
    if let Some(program) = pending.program {
        program.after_transform::<TRACE, R>(state, registry, trace);
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopySource {
    CarriableArtifact,
    NearbyMinion,
    EnemyMinion,
}

impl CardId {
    pub(crate) fn copies_enemy_on_entry(self) -> bool {
        self.entry_copy_rule() == Some(CopySource::EnemyMinion)
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct EntryCopy {
    pub(super) card: CardId,
    pub(super) owner: PlayerId,
    pub(super) player: PlayerId,
    pub(super) dest: Loc,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    from_hand: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(super) copied_token: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(super) banish_after_entry: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    effect: Option<EffectEntries>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    aura_source: Option<u16>,
}

impl AccessPayload for EntryCopy {
    fn player(self) -> PlayerId {
        self.player
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if player != self.player {
            return;
        }
        if let Some(source) = self.aura_source {
            for anchor_sq in crate::ecs::geometry::squares(crate::ecs::forms::copy_anchors(state, source, self.dest)) {
                offer(Action::PlaceAuraCopy { anchor_sq });
            }
        } else if self.card.entry_copy_rule() == Some(CopySource::CarriableArtifact) {
            offer(Action::ChooseArtifact { artifact_id: None });
            for (_, artifact) in mimic_sources(state) {
                if !self.effect.is_some_and(|effect| effect.reserves(artifact.id)) {
                    offer(Action::ChooseArtifact { artifact_id: Some(artifact.id) });
                }
            }
        } else {
            if !self.card.copies_enemy_on_entry() {
                offer(Action::ChooseEntity { entity_id: None });
            }
            for unit_id in self.sources(state) {
                offer(Action::ChooseEntity { entity_id: Some(unit_id) });
            }
        }
    }
}

impl EntryCopy {
    pub(crate) fn physical_card(self) -> Option<(PlayerId, CardId)> {
        (!self.copied_token).then_some((self.owner, self.card))
    }

    pub(crate) fn cancel(self, state: &mut GameState) {
        if let Some(effect) = self.effect {
            effect.cancel(state);
        } else if let Some((owner, card)) = self.physical_card() {
            state.players[usize::from(owner)].banished.push(card);
        }
    }

    fn sources(self, state: &GameState) -> impl Iterator<Item = u16> + '_ {
        let nearby = nearby_mask(self.dest.sq, state.edges_connected());
        let regions = regions_at(state, self.dest);
        state.units.iter().filter_map(move |unit| {
            (!unit.is_avatar
                && !unit.marked_for_death
                && (unit.card.def().card_type != CardType::Aura
                    || (self.effect.is_none_or(|effect| effect.aura_slots_reserved() < state.auras.remaining_capacity())
                        && crate::ecs::forms::can_copy(state,unit.id,self.dest)))
                && (!crate::casting::artifact::copied_as_artifact(unit.card)
                    || (state.remaining_artifact_slots() > 0 && state.next_id != 0))
                && crate::casting::minion::can_summon_at(state, self.player, unit.card, self.dest)
                && if self.card.copies_enemy_on_entry() {
                    unit.controller != self.player
                } else {
                    locations(state, unit)
                        .any(|at| nearby & bit(at.sq) != 0 && regions & regions_at(state, at) != 0)
                })
            .then_some(unit.id)
        })
    }
}

fn mimic_sources(state: &GameState) -> impl Iterator<Item = (usize, &crate::state::Artifact)> {
    state.artifacts.iter().enumerate().filter(|(_, artifact)| {
        let def = artifact.card.def();
        state.units.remaining_capacity() != 0
            && !def.is_monument
            && !def.keywords.has(Keywords::AUTOMATON)
    })
}

pub(crate) fn prepare_mimic_transform(
    state: &mut GameState,
    id: u16,
    card: CardId,
    owner: PlayerId,
    controller: PlayerId,
    copied_token: bool,
) -> Result<ArtifactTransform, &'static str> {
    let (index, artifact) = mimic_sources(state)
        .find(|(_, artifact)| artifact.id == id)
        .ok_or("invalid artifact to transform")?;
    let dest = Loc { sq: artifact.sq, region: artifact.region };
    let unit = entry_unit(state, card, owner, controller, dest);
    ArtifactTransform::prepare(state, index, unit, copied_token)
        .map_err(|_| "invalid artifact transformation")
}

pub(crate) fn offer_effect_copy(state: &mut GameState, entry: EffectEntry, effect: EffectEntries) -> bool {
    let copy = EntryCopy {
        card: entry.card,
        owner: entry.owner,
        player: entry.controller,
        dest: entry.dest,
        from_hand: false,
        copied_token: false,
        banish_after_entry: false,
        effect: Some(effect),
        aura_source: None,
    };
    copy.offer(state)
}

pub(crate) fn offer_entry_copy(
    state: &mut GameState,
    card: CardId,
    owner: PlayerId,
    player: PlayerId,
    dest: Loc,
    from_hand: bool,
    copied_token: bool,
    banish_after_entry: bool,
) -> bool {
    let copy = EntryCopy {
        card,
        owner,
        player,
        dest,
        from_hand,
        copied_token: copied_token || banish_after_entry,
        banish_after_entry,
        effect: None,
        aura_source: None,
    };
    copy.offer(state)
}

impl EntryCopy {
    fn offer(self, state: &mut GameState) -> bool {
        let Some(source) = self.card.entry_copy_rule() else { return false };
        // Optional choices start with a pass. A pass alone never opens a frame.
        let optional = source != CopySource::EnemyMinion;
        let Some(prompt) = AccessPrompt::new_if(state, self, |choices| choices.len() > usize::from(optional)) else {
            return false;
        };
        state.entry_copy = Some(prompt);
        true
    }
}

pub(crate) fn respond_entry_copy<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let copy = state
        .entry_copy
        .as_ref()
        .ok_or("no copy choice pending")?
        .payload();
    if let Some(effect) = copy.effect && let Action::ChooseArtifact { artifact_id } = action {
        AccessPrompt::complete(&mut state.entry_copy, player, action, "invalid Mimic choice")?;
        effect.choose::<TRACE, R>(artifact_id, None, state, registry, trace);
        return Ok(());
    }
    if let (Some(effect), Some(source), Action::PlaceAuraCopy { anchor_sq }) =
        (copy.effect, copy.aura_source, action)
    {
        AccessPrompt::complete(&mut state.entry_copy, player, action, "invalid aura copy placement")?;
        effect.choose::<TRACE, R>(None, Some(EffectCopy::Aura { source, anchor_sq }), state, registry, trace);
        return Ok(());
    }
    let source = match (copy.card.entry_copy_rule(), action) {
        (Some(CopySource::EnemyMinion), Action::ChooseEntity { entity_id: Some(id) }) => Some(id),
        (Some(CopySource::NearbyMinion), Action::ChooseEntity { entity_id: source }) => source,
        (Some(CopySource::CarriableArtifact), Action::ChooseArtifact { artifact_id: None }) => None,
        (Some(CopySource::CarriableArtifact), Action::ChooseArtifact { artifact_id: Some(id) }) if player == copy.player => {
            let plan = prepare_mimic_transform(state, id, copy.card, copy.owner, copy.player, copy.copied_token)?;
            AccessPrompt::complete(&mut state.entry_copy, player, action, "invalid Mimic choice")?;
            let id = plan.commit(state);
            if copy.banish_after_entry {
                state.pending_entry_copy = Some(id);
            }
            check_state_based_with::<TRACE, R>(state, registry, trace);
            if copy.banish_after_entry {
                let mut batch = EntryBatch::default();
                batch.banish_after_entry(id);
                batch.resume::<TRACE, R>(state, registry, trace);
            }
            return Ok(());
        }
        _ => return Err("invalid summon choice"),
    };
    let form = source
        .map(|id| {
            copy.sources(state)
                .find(|&source| source == id)
                .and_then(|id| state.unit_index(id))
                .map(|index| state.units[index].card)
                .ok_or("invalid minion to copy")
        })
        .transpose()?;
    if let Some(effect) = copy.effect {
        AccessPrompt::complete(&mut state.entry_copy, player, action, "invalid copy choice")?;
        if let Some(source) = source && form.is_some_and(|card| card.def().card_type == CardType::Aura) {
            let anchors = crate::ecs::forms::copy_anchors(state, source, copy.dest);
            if anchors.count_ones() > 1 {
                state.entry_copy = Some(AccessPrompt::new(state, EntryCopy { aura_source: Some(source), ..copy }));
            } else {
                let anchor_sq = anchors.trailing_zeros() as u8;
                effect.choose::<TRACE, R>(None, Some(EffectCopy::Aura { source, anchor_sq }), state, registry, trace);
            }
        } else {
            let chosen = form.map(|card| match source {
                Some(original) if copy.card.copies_enemy_on_entry() => EffectCopy::Enemy { card, original },
                _ => EffectCopy::Minion(card),
            });
            effect.choose::<TRACE, R>(None, chosen, state, registry, trace);
        }
        return Ok(());
    }
    let card = copy.card;
    if let Some(id) = source && form.is_some_and(|card| card.def().card_type == CardType::Aura) {
        AccessPrompt::complete(&mut state.entry_copy, player, action, "invalid copy choice")?;
        crate::ecs::forms::copy::<TRACE,R>(state, copy, id, registry, trace);
        return Ok(());
    }
    if form.is_some_and(|card| card.def().card_type == CardType::Magic) {
        AccessPrompt::complete(&mut state.entry_copy, player, action, "invalid copy choice")?;
        if !copy.banish_after_entry && let Some((owner, card)) = copy.physical_card() {
            state.put_in_cemetery(owner, card);
        }
        check_state_based_with::<TRACE, R>(state, registry, trace);
        return Ok(());
    }
    if let Some(form) = form.filter(|&form| crate::casting::artifact::copied_as_artifact(form)) {
        AccessPrompt::complete(&mut state.entry_copy, player, action, "invalid copy choice")?;
        let id = crate::casting::artifact::place_copy(
            state, form, card, copy.owner, copy.player, copy.dest, copy.copied_token,
        ).expect("offered artifact copy");
        let mut batch = EntryBatch::default();
        batch.push(id);
        if copy.banish_after_entry {
            state.pending_entry_copy = Some(id);
            batch.banish_after_entry(id);
        }
        batch.resume::<TRACE, R>(state, registry, trace);
        return Ok(());
    }
    let entry = MinionEntry::prepare_copy(state, card, copy.owner, copy.player, copy.dest, form, source)
        .map_err(|_| "invalid minion entry")?;
    let entry = if copy.copied_token { entry.as_copied_token() } else { entry };
    AccessPrompt::complete(&mut state.entry_copy, player, action, "invalid copy choice")?;
    let blocked = !copy.from_hand && entry.blocked(state);
    if let Some(id) = entry.enter_cast(state, blocked, copy.banish_after_entry, false) {
        crate::summon::finish_cast_entry::<TRACE, R>(state, id, copy.banish_after_entry, registry, trace);
    }
    Ok(())
}

pub(crate) struct SiteTransform {
    pub threshold: Thresholds,
    pub tribe: crate::tribes::Tribes,
    pub flooded_rubble: bool,
}

/// Replace the physical site while retaining its controller, marks and occupancy.
/// Transforming does not destroy or replay the site.
pub(crate) fn transform_site_from_zone(state: &mut GameState, player: PlayerId, sq: u8, form: CardId) {
    let site = state.sites[usize::from(sq)].as_mut().expect("validated site");
    let previous = site.physical_card();
    let owner = site.owner;
    let foundation = site.foundation.take().and_then(|base| base.physical);
    site.card = form;
    site.owner = player;
    site.copy_card = None;
    site.face_down = None;
    site.trap_revealed = false;
    site.chosen_affinity = None;
    if !previous.def().is_token {
        state.players[usize::from(owner)].banished.push(previous);
    }
    if let Some((card, owner)) = foundation {
        state.players[usize::from(owner)].banished.push(card);
    }
    state.refresh_ongoing_effects();
}

pub(crate) fn can_transform_site(state: &GameState, player: PlayerId, sq: u8) -> bool {
    available_transform(state, player, sq).is_some()
}

fn available_transform(state: &GameState, player: PlayerId, sq: u8) -> Option<(&Site, SiteTransform)> {
    if state.phase != Phase::Main
        || state.active_player != player
        || state.units.is_full()
        || state.next_id == 0
        || state.next_effect_timestamp.checked_add(1).is_none()
    {
        return None;
    }
    let site = state.sites.get(usize::from(sq))?.as_ref()?;
    let rule = site.card.site_transform()?;
    if site.controller != player || site.is_rubble || site.face_down.is_some() || site.silenced
        || crate::courts::site_is_disabled(state, site)
        || state.site_silence_mask() & bit(sq) != 0
        || state.acid_rain_at(sq)
        || !state.thresholds_of(player).meets(rule.threshold)
    {
        return None;
    }
    Some((site, rule))
}

pub(crate) fn transform_site(
    state: &mut GameState,
    player: PlayerId,
    sq: u8,
) -> Result<CardId, &'static str> {
    let (&site, rule) = available_transform(state, player, sq).ok_or("site cannot transform")?;
    let mut unit = entry_unit(
        state,
        site.card,
        site.owner,
        site.controller,
        Loc {
            sq,
            region: Region::Surface,
        },
    );
    unit.copied_from = site.copy_card;
    unit.entered_turn = site.entered_turn.unwrap_or(0);
    unit.tapped = site.tapped;
    unit.ward = site.ward;
    unit.stealth = false;
    unit.silenced = site.silenced;
    let plan = SpawnPlan::prepare(state, NewEntity::Unit(unit))
        .map_err(|_| "site cannot become a unit")?;
    let entered_at = state.effect_timestamp();
    let rubble = Site {
        entered_at,
        entered_turn: Some(state.turn),
        flooded_at: rule.flooded_rubble.then_some(entered_at),
        ..Site::rubble(site.owner, sq)
    };
    state.sites[usize::from(sq)] = Some(rubble);
    plan.commit(state);
    state.refresh_ongoing_effects();
    Ok(site.card)
}
