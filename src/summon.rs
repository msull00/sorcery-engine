use crate::engine::SiteSelection;
pub(crate) mod reveal;
mod entry_marks;
pub(crate) mod stealth_genesis;
pub(crate) mod unit_genesis;

use crate::generated_rule_permissions::SummonModifier::*;

use crate::cards::{CardId, CardType, Keywords};
use crate::ecs::frame::{DecisionId, FrameId};
use crate::ecs::lifecycle::{NewEntity, SpawnFault, SpawnPlan, Spawned};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, begin_minion_entry, check_state_based_with};
use crate::grid::{GRID_W, Loc, Region, adjacent_mask, bit, nearby_mask};
use crate::stackvec::StackVec;
use crate::state::{GameState, Phase, PlayerId, Unit};

fn mock_court_cost(state: &GameState, card: CardId) -> u8 {
    state.sites.iter().flatten().filter_map(|site| {
        let Surcharge {rarity,mana}=site.card.summon_modifier()? else {return None};
        (rarity.matches(card.def().rarity) && !site.is_rubble && !state.site_is_silenced(site.sq) && !state.acid_rain_at(site.sq)).then_some(mana)
    }).fold(0,u8::saturating_add)
}

// Order of the White Wing replaces the summon itself. Check every portion
// against current sources, including abilities granted to another bearer.
fn blocked_by_order(state: &GameState, entrant: &Unit) -> bool {
    state.units.iter().any(|unit| {
        crate::abilities_layer::has_active_rule(state, unit, |card| {
            let Some(BanishUnlessHandCast { diagonal }) = card.summon_modifier() else { return false };
            crate::ecs::geometry::in_proximity(state, unit, entrant, diagonal)
        })
    })
}

/// Snapshot this replacement for *all* participants before a simultaneous
/// batch places its first minion. A new Order cannot prevent its companions.
pub(crate) fn order_banishes(state: &GameState, card: CardId, player: PlayerId, dest: Loc) -> bool {
    blocked_by_order(state, &entry_unit(state, card, player, player, dest))
}

pub(crate) fn enter(
    state: &mut GameState, card: CardId, owner: PlayerId, controller: PlayerId, dest: Loc,
) -> Option<u16> {
    MinionEntry::prepare(state, card, owner, controller, dest).ok()?.enter(state)
}

pub(crate) fn enter_in_batch(
    state: &mut GameState, card: CardId, player: PlayerId, dest: Loc, blocked: bool,
) -> Option<u16> {
    MinionEntry::prepare(state, card, player, player, dest).ok()?.enter_in_batch(state, blocked)
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Origin {
    // Only cemetery cards remain in their original zone until entry commits.
    Cemetery(usize),
    Realm,
    Spellbook,
    Collection,
    Hand,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct EffectEntry {
    pub(crate) card: CardId,
    pub(crate) owner: PlayerId,
    pub(crate) controller: PlayerId,
    pub(crate) dest: Loc,
    pub(crate) blocked: bool,
    origin: Origin,
    pub(crate) artifact: Option<u16>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) copy: Option<EffectCopy>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum EffectCopy {
    Minion(CardId),
    Enemy { card: CardId, original: u16 },
    Aura { source: u16, anchor_sq: u8 },
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum EntrySource {
    Effect(EffectCtx),
    RowDeal { controller: PlayerId, charge_at_deaths_door:bool, spell: Option<(CardId, PlayerId)> },
    AuraExpiry(crate::aura_expiry::Landing),
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Placement {
    Tapped,
    DeathToken(CardId),
    TrackReturn,
    /// Resume the caller after all entry triggers. Only a successful placement
    /// schedules the follow-up, even if it later leaves during Genesis.
    ContinueGenesis(AfterEntry),
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum AfterEntry {
    Banish(u16),
    Flip(u16),
    ShuffleIntoSpellbook(u16),
    DrawSpells { player: PlayerId, count: u8 },
}

impl AfterEntry {
    /// An occurrence ID survives compaction, unlike a slot. Never fetch a
    /// replacement printing from another zone if the original already left.
    pub(crate) fn apply<const TRACE: bool>(self, state: &mut GameState, trace: &mut Vec<TraceHit>) -> bool {
        match self {
            Self::DrawSpells { player, count } => {
                let deck = crate::engine::DeckChoice::Spellbook;
                crate::resolution::draw::cards::<TRACE>(state, player, deck, usize::from(count), trace);
                true
            }
            Self::Banish(id) => banish_pending_entry_copy(state, id),
            Self::Flip(id) => {
                if let Some(i) = state.unit_index(id) {
                    state.units[i].flipped = true;
                    let unit = state.units[i];
                    // Only the Druid has a back. Any other Avatar that flips is no longer an Avatar.
                    if unit.is_avatar && unit.physical_card().companion_rule().is_none() {
                        crate::catalog::permanent_actions::lose(state, unit.controller);
                    }
                }
                false
            }
            Self::ShuffleIntoSpellbook(id) => {
                let Some(slot) = state.unit_index(id) else { return false };
                crate::ecs::lifecycle::shuffle_unit_into_spellbook(state, slot)
            }
        }
    }
}

/// Declare entry alternatives for the entire effect before changing the realm.
/// Normal entrants are placed together, then their Genesis and arrival run.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct EffectEntries {
    source: EntrySource,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    placement: Option<Placement>,
    entries: [Option<EffectEntry>; GRID_W],
    next: usize,
}

impl EffectEntries {
    pub(crate) fn new(source: EntrySource, entries: impl IntoIterator<Item = EffectEntry>) -> Self {
        let mut slots = [None; GRID_W];
        for (index, entry) in entries.into_iter().enumerate() {
            slots[index] = Some(entry);
        }
        Self { source, entries: slots, next: 0, placement: None }
    }

    pub(crate) fn on_placement(mut self, effect: Placement) -> Self {
        self.placement = Some(effect);
        self
    }

    pub(crate) fn reserves(self, id: u16) -> bool {
        self.entries[..self.next]
            .iter()
            .flatten()
            .any(|entry| entry.artifact == Some(id))
    }

    pub(crate) fn aura_slots_reserved(self) -> usize {
        self.entries[..self.next].iter().flatten()
            .filter(|entry| matches!(entry.copy, Some(EffectCopy::Aura { .. })))
            .count()
    }

    pub(crate) fn choose<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        artifact: Option<u16>,
        copy: Option<EffectCopy>,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let entry = self.entries[self.next].as_mut().expect("summon choice pending");
        entry.artifact = artifact;
        entry.copy = copy;
        if let Some(EffectCopy::Minion(form) | EffectCopy::Enemy { card: form, .. }) = copy {
            entry.blocked = order_banishes(state, form, entry.controller, entry.dest);
        }
        self.next += 1;
        self.resume::<TRACE, R>(state, registry, trace);
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        while let Some(entry) = self.entries.get(self.next).copied().flatten() {
            if !entry.blocked && entry.card.entry_copy_rule().is_some()
                && crate::ecs::identity::offer_effect_copy(state, entry, self)
            {
                return;
            }
            self.next += 1;
        }

        let mut ids = StackVec::<u16, GRID_W>::new();
        let mut transformed = None;
        let mut copied_aura = false;
        let mut aura_reactions = smallvec::SmallVec::<[_; 1]>::new();
        for entry in self.entries.into_iter().flatten() {
            if let Some(artifact) = entry.artifact {
                if let Ok(plan) = crate::ecs::identity::prepare_mimic_transform(
                    state, artifact, entry.card, entry.owner, entry.controller, false,
                ) {
                    entry.remove_from_cemetery(state);
                    transformed = Some(plan.commit(state));
                } else if entry.detached() {
                    state.players[usize::from(entry.owner)].banished.push(entry.card);
                }
                continue;
            }
            if let Some(EffectCopy::Aura { source, anchor_sq }) = entry.copy {
                if let Some(row) = crate::ecs::forms::copied_aura(state, entry.card, entry.owner, entry.controller, source, anchor_sq)
                    && let Ok(plan) = SpawnPlan::prepare(state, NewEntity::Aura(row))
                {
                    let reactions = crate::casting::permanent::aura_entry_reactions(
                        state, entry.controller, row.card, row.sq_mask, row.entered_at,
                    );
                    if !reactions.is_empty() {
                        aura_reactions.push((entry.controller, reactions));
                    }
                    entry.remove_from_cemetery(state);
                    state.effect_timestamp();
                    let Spawned::Aura(id) = plan.commit(state) else { unreachable!("summoned aura plan") };
                    ids.push(id.into());
                    copied_aura = true;
                    entry.trace_placement::<TRACE>(self.source, trace);
                } else if entry.detached() {
                    state.players[usize::from(entry.owner)].banished.push(entry.card);
                }
                continue;
            }
            let (form, original) = match entry.copy {
                Some(EffectCopy::Minion(card)) => (Some(card), None),
                Some(EffectCopy::Enemy { card, original }) => (Some(card), Some(original)),
                _ => (None, None),
            };
            if form.is_some_and(|card| card.def().card_type == CardType::Magic) {
                if entry.detached() {
                    state.put_in_cemetery(entry.owner, entry.card);
                }
                continue;
            }
            if let Some(form) = form.filter(|&form| crate::casting::artifact::copied_as_artifact(form)) {
                if let Some(id) = crate::casting::artifact::place_copy(
                    state, form, entry.card, entry.owner, entry.controller, entry.dest, false,
                ) {
                    entry.remove_from_cemetery(state);
                    ids.push(id);
                    entry.trace_placement::<TRACE>(self.source, trace);
                } else if entry.detached() {
                    state.players[usize::from(entry.owner)].banished.push(entry.card);
                }
                continue;
            }
            let Ok(plan) = MinionEntry::prepare_copy(state, entry.card, entry.owner, entry.controller, entry.dest, form, original) else {
                if entry.detached() {
                    state.players[usize::from(entry.owner)].banished.push(entry.card);
                }
                continue;
            };
            entry.remove_from_cemetery(state);
            if let Some(id) = plan.enter_in_batch(state, entry.blocked) {
                match self.placement {
                    Some(Placement::Tapped) => {
                        if let Some(index) = state.unit_index(id) {
                            state.units[index].tapped = true;
                        }
                    }
                    Some(Placement::TrackReturn) => crate::catalog::minion_drags::track_return(state, id),
                    Some(Placement::DeathToken(token)) => crate::catalog::minion_drags::grant_death_token(state, id, token),
                    Some(Placement::ContinueGenesis(_)) | None => {}
                }
                ids.push(id);
                entry.trace_placement::<TRACE>(self.source, trace);
            }
        }
        if copied_aura {
            state.refresh_ongoing_effects();
        }
        for (actor, reactions) in aura_reactions {
            crate::sites::rules::resolve_vindictive::<TRACE>(state, actor, &reactions, 1, HookKind::SiteModified, trace);
        }

        match self.source {
            EntrySource::Effect(_) => {
                state.simultaneous_passives(ids.as_slice());
                let mut batch = EntryBatch::default();
                if let Some(Placement::ContinueGenesis(effect)) = self.placement {
                    if let Some(outer) = crate::catalog::minion_drags::take_entry(state) {
                        batch = batch.then_resume(outer);
                    }
                    if !ids.is_empty() || transformed.is_some() {
                        batch.finish = Some(effect);
                    }
                }
                for &id in &ids {
                    batch.push(id);
                }
                batch.resume::<TRACE, R>(state, registry, trace);
            }
            EntrySource::RowDeal { controller, spell, charge_at_deaths_door } => crate::resolution::entry_order::Order::start::<TRACE, R>(
                state, controller, spell, charge_at_deaths_door, ids.as_slice(), registry, trace,
            ),
            EntrySource::AuraExpiry(landing) => {
                let striker = ids.first().copied().or(transformed);
                if let Some(id) = striker {
                    let mut batch = EntryBatch::default();
                    let landing = if state.unit_index(id).is_some() { landing.bind_landing(state, id) } else { landing };
                    batch.aura_expiry = Some((landing, id));
                    if transformed.is_some() {
                        check_state_based_with::<TRACE, R>(state, registry, trace);
                    } else {
                        batch.push(id);
                    }
                    batch.resume::<TRACE, R>(state, registry, trace);
                } else {
                    landing.after_entry::<TRACE, R>(state, None, registry, trace);
                }
                return;
            }
        }
        // Ordinary arrivals already settle after their Genesis. A batch
        // consisting solely of transformations has no arrival to do so.
        if transformed.is_some() && ids.is_empty() {
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
    }

    pub(crate) fn cancel(self, state: &mut GameState) {
        for entry in self.entries.into_iter().flatten().filter(EffectEntry::detached) {
            state.players[usize::from(entry.owner)].banished.push(entry.card);
        }
        if let EntrySource::RowDeal { spell: Some((card, owner)), .. } = self.source {
            state.put_in_cemetery(owner, card);
        }
    }
}

/// Reuse the physical card while retiring its previous occurrence. Leave
/// an impossible return to normal death cleanup. Once detached, ordinary
/// entry replacements, choices, Genesis and arrival own the card.
pub(crate) fn resummon<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    index: usize,
    dest: Loc,
    placement: Option<Placement>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    use crate::ecs::lifecycle::{UnitDestination, extract_unit_at};

    let original = state.units[index];
    if state.unit_is_token(&original) || state.next_id == 0 {
        return;
    }
    let card = original.physical_card();
    let allowed = crate::casting::minion::effect_locations(state, ctx.controller, card, &state.terrain_masks());
    if allowed[dest.region as usize] & bit(dest.sq) == 0 {
        return;
    }
    // Removing the old occurrence also frees its slot at full capacity.
    if extract_unit_at(state, index, UnitDestination::Escrow).is_err() {
        return;
    }
    let entry = EffectEntry::new(state, Origin::Realm, card, original.owner, ctx.controller, dest);
    let mut batch = EffectEntries::new(EntrySource::Effect(ctx), [entry]);
    batch.placement = placement;
    batch.resume::<TRACE, R>(state, registry, trace);
}

impl EffectEntry {
    pub(crate) fn new(
        state: &GameState, origin: Origin, card: CardId, owner: PlayerId, controller: PlayerId, dest: Loc,
    ) -> Self {
        Self {
            card, owner, controller, dest, origin,
            blocked: order_banishes(state, card, controller, dest), artifact: None, copy: None,
        }
    }

    fn detached(&self) -> bool {
        !matches!(self.origin, Origin::Cemetery(_))
    }

    fn trace_placement<const TRACE: bool>(self, source: EntrySource, trace: &mut Vec<TraceHit>) {
        if !TRACE { return; }
        let EntrySource::Effect(ctx) = source else { return };
        let source = ctx.source_card;
        let source_controller = ctx.controller;
        let dest = self.dest;
        let hook_kind = match self.origin {
            // No pile transfer occurs on a direct return from the realm.
            Origin::Realm => return,
            Origin::Cemetery(_) => HookKind::CemeteryPlacement { source, source_controller, dest },
            Origin::Spellbook => HookKind::SpellbookPlacement { source, source_controller, dest },
            Origin::Collection => HookKind::CollectionPlacement { source, source_controller, dest },
            Origin::Hand => HookKind::HandPlacement { source, source_controller, dest },
        };
        trace.push(TraceHit { card: self.card, controller: self.controller, hook_kind });
    }

    fn remove_from_cemetery(self, state: &mut GameState) {
        if let Origin::Cemetery(index) = self.origin {
            let card = state.players[usize::from(self.owner)].remove_cemetery_card(index);
            debug_assert_eq!(card, self.card);
        }
    }
}

pub(crate) fn finish_cast_entry<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    id: u16,
    banish: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if banish {
        let mut batch = EntryBatch::default();
        batch.push(id);
        batch.banish_after_entry(id);
        batch.resume::<TRACE, R>(state, registry, trace);
    } else {
        crate::engine::finish_minion_entry::<TRACE, R>(state, id, registry, trace);
    }
}

/// Returns whether removing an aura changed the active realm effects.
pub(crate) fn banish_pending_entry_copy(state: &mut GameState, id: u16) -> bool {
    if state.unit_index(id).is_some() {
        crate::effects::banish_minion(state, id, false);
        return false;
    }
    if let Some(index) = state.auras.iter().position(|aura| aura.id == id)
        && state.aura_is_token(&state.auras[index])
    {
        crate::ecs::lifecycle::banish_aura(state, index);
        return true;
    }
    if let Some(index) = state.artifacts.iter().position(|artifact| artifact.id == id) {
        use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, remove_artifact_at};
        let _ = remove_artifact_at(state, index, ArtifactDestination::Banished, ArtifactOrder::KeepOrder);
        return true;
    }
    false
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct MinionEntry(SpawnPlan);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature="ecs-replay",derive(serde::Serialize))]
pub(crate) enum CastEffect {
    Undead,
    Kill { victim:u16, silence_first:bool },
}

/// A declared effect belongs to the cast. It survives loss of the entering
/// unit's abilities, but only resolves after entry settlement leaves it alive.
pub(crate) fn resolve_cast_effects<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    while !s.has_pending_response() && s.phase != crate::state::Phase::Over {
        let Some((i, id, silence_first)) = s
            .units
            .iter()
            .enumerate()
            .find_map(|(i, u)| match u.cast_effect {
                Some(CastEffect::Kill { victim:id, silence_first }) if u.is_alive() => Some((i, id, silence_first)),
                _ => None,
            })
        else {
            return;
        };
        s.units[i].cast_effect = None;
        if let Some(v) = s.unit_index(id) {
            if silence_first {
                s.units[v].ongoing_silence = false;
                s.units[v].silenced = true;
            }
            crate::effects::kill_unit_id(s, id);
            check_state_based_with::<TRACE, R>(s, r, tr);
        }
    }
}

impl MinionEntry {
    pub(crate) fn with_cast_effect(
        self,
        state: &GameState,
        effect: CastEffect,
    ) -> Result<Self, &'static str> {
        let NewEntity::Unit(mut unit) = self.0.entry() else {
            unreachable!()
        };
        unit.cast_effect = Some(effect);
        SpawnPlan::prepare(state, NewEntity::Unit(unit))
            .map(Self)
            .map_err(|_| "invalid entry")
    }
    pub(crate) fn has_cast_effect(self) -> bool {
        matches!(self.0.entry(),NewEntity::Unit(u) if u.cast_effect.is_some())
    }

    pub(crate) fn inheriting(
        state: &GameState, card: CardId, owner: PlayerId, player: PlayerId, dest: Loc, ally: u16, inherited: CardId,
    ) -> Result<Self, SpawnFault> {
        let mut unit = entry_unit(state, card, owner, player, dest);
        unit.inherited = std::num::NonZeroU16::new(ally).map(|id| (id, inherited));
        SpawnPlan::prepare(state, NewEntity::Unit(unit)).map(Self)
    }

    pub(crate) fn offering(self) -> Option<u16> {
        let NewEntity::Unit(unit) = self.0.entry() else { unreachable!("minion entry plan") };
        unit.inherited.map(|(id, _)| id.get())
    }

    pub(crate) fn sylvan_sites(self) -> u32 {
        let NewEntity::Unit(unit) = self.0.entry() else { unreachable!("minion entry plan") };
        use crate::generated_cards::{BEAST_MINION_TYPE, FAERIE_MINION_TYPE};
        if unit.minion_types() & (BEAST_MINION_TYPE | FAERIE_MINION_TYPE) != 0 {
            crate::ecs::geometry::occupied_squares(&unit)
        } else {
            0
        }
    }

    pub(crate) fn renew(self, state: &GameState) -> Option<Self> {
        let plan = SpawnPlan::prepare(state, self.0.entry()).ok().map(Self)?;
        Some(if self.is_copied_token() { plan.as_copied_token() } else { plan })
    }

    pub(crate) fn cancel_paid(self, state: &mut GameState) {
        let NewEntity::Unit(unit) = self.0.entry() else { unreachable!("minion entry plan") };
        let card = unit.physical_card();
        if !self.is_copied_token() && !card.def().is_token {
            state.put_in_cemetery(unit.owner, card);
        }
    }

    pub(crate) fn as_copied_token(self) -> Self {
        Self(self.0.as_copied_token())
    }

    pub(crate) fn is_copied_token(self) -> bool {
        self.0.is_copied_token()
    }

    pub(crate) fn prepare(
        state: &GameState,
        card: CardId,
        owner: PlayerId,
        controller: PlayerId,
        dest: Loc,
    ) -> Result<Self, SpawnFault> {
        SpawnPlan::prepare(state, NewEntity::Unit(entry_unit(state, card, owner, controller, dest))).map(Self)
    }

    pub(crate) fn prepare_spirit(
        state: &GameState,
        card: CardId,
        owner: PlayerId,
        controller: PlayerId,
        dest: Loc,
        power: i16,
    ) -> Result<Self, SpawnFault> {
        let mut unit = entry_unit(state, card, owner, controller, dest);
        unit.animist_spirit_power = Some(power);
        unit.stealth = false;
        unit.ward = false;
        SpawnPlan::prepare(state, NewEntity::Unit(unit)).map(Self)
    }

    /// The minion this entry is a copy of, if it enters as one.
    pub(crate) fn copy_form(self) -> Option<CardId> {
        let NewEntity::Unit(unit) = self.0.entry() else { unreachable!("minion entry plan") };
        unit.copied_from.map(|_| unit.card)
    }

    pub(crate) fn animist_spirit_power(self) -> Option<i16> {
        let NewEntity::Unit(unit) = self.0.entry() else { unreachable!("minion entry plan") };
        unit.animist_spirit_power
    }

    pub(crate) fn prepare_copy(
        state: &GameState,
        card: CardId,
        owner: PlayerId,
        controller: PlayerId,
        dest: Loc,
        form: Option<CardId>,
        original: Option<u16>,
    ) -> Result<Self, SpawnFault> {
        let mut unit = entry_unit(state, form.unwrap_or(card), owner, controller, dest);
        unit.copied_from = form.map(|_| card);
        if card.copies_enemy_on_entry() {
            unit.twin_of = original.and_then(std::num::NonZeroU16::new);
        }
        SpawnPlan::prepare(state, NewEntity::Unit(unit)).map(Self)
    }

    pub(crate) fn blocked(self, state: &GameState) -> bool {
        let NewEntity::Unit(unit) = self.0.entry() else { unreachable!("prepared minion entry") };
        blocked_by_order(state, &unit)
    }

    pub(crate) fn enter(self, state: &mut GameState) -> Option<u16> {
        self.enter_in_batch(state, self.blocked(state))
    }

    pub(crate) fn enter_in_batch(self, state: &mut GameState, blocked: bool) -> Option<u16> {
        self.enter_with_marks(state, blocked, false, false, false)
    }

    pub(crate) fn enter_cast(self, state: &mut GameState, blocked: bool, copy: bool, replace_avatar: bool) -> Option<u16> {
        use crate::ecs::geometry::{occupied_squares, squares};
        let NewEntity::Unit(unit) = self.0.entry() else { unreachable!("prepared minion entry") };
        let stealth = squares(occupied_squares(&unit))
            .filter_map(|sq| state.sites[usize::from(sq)].as_ref())
            .any(|site| crate::catalog::site_modifiers::grants_stealthed_cast(state, site, unit.controller))
            && !state.unit_ignores_site_abilities(&unit);
        self.enter_with_marks(state, blocked, copy, replace_avatar, stealth)
    }

    fn enter_with_marks(
        self, state: &mut GameState, blocked: bool, copy: bool, replace_avatar: bool, stealth: bool,
    ) -> Option<u16> {
        let NewEntity::Unit(unit) = self.0.entry() else {
            unreachable!("prepared minion entry")
        };
        let dest = Loc { sq: unit.sq, region: unit.region };
        let card = unit.physical_card();
        let terrain = state.terrain_masks();
        let prohibited = if let Some(power) = unit.animist_spirit_power {
            !crate::catalog::animist::entry_allowed(state, unit.controller, &terrain, dest, power)
        } else {
            !crate::casting::minion::summon_allowed(state, unit.controller, card, dest, &terrain)
                || (unit.card != card && !crate::casting::minion::summon_allowed(state, unit.controller, unit.card, dest, &terrain))
        };
        if blocked || prohibited || !state.pay_mana(unit.controller, mock_court_cost(state, card)) {
            if !copy && !self.is_copied_token() && !card.def().is_token {
                state.players[usize::from(unit.owner)].banished.push(card);
            }
            return None;
        }

        // A Deathspeaker copy that becomes an Avatar is immune to the
        // post-entry banish and keeps token identity for its time in the realm.
        let plan = if copy && replace_avatar { self.0.as_copied_token() } else { self.0 };
        let Spawned::Unit(id) = plan.commit(state) else { unreachable!("prepared minion entry") };
        if stealth {
            state.units.last_mut().expect("new minion").stealth = true;
            state.site_modifiers.stealthed_cast = Some(id.into());
        }
        if replace_avatar {
            crate::ecs::lifecycle::replace_avatar(state, unit.controller, id.into());
            return Some(id.into());
        }
        if copy {
            state.pending_entry_copy = Some(id.into());
        }
        state.refresh_ongoing_effects();
        // Entry marks are provisional until continuous effects have settled.
        // Later silence never revokes a mark the minion already received.
        let entering = state.units.last_mut().expect("new minion");
        if entering.silenced && (entering.stealth || entering.ward) {
            entering.stealth = false;
            entering.ward = false;
            state.refresh_ongoing_effects();
        }
        let entering = state.units.last().expect("new minion");
        // A Shackled Demon is disabled as it enters, not by a Genesis.
        if !entering.silenced
            && matches!(entering.card.zone_plan(), Some(crate::generated_rule_permissions::ZonePlan::BindUntilSpellcaster { on_entry: true }))
        {
            crate::catalog::zone_choices::bind_until_released(state, id.into());
        }
        let unit = *state.units.last().expect("new minion");
        crate::catalog::special_actions::on_cast_entry(state, id.into(), card, unit.controller, dest);
        if crate::ecs::geometry::banish_void_entry(state, id.into(), crate::ecs::geometry::occupied_squares(&unit)) {
            return None;
        }
        crate::catalog::lance::on_entry(state, unit);
        crate::catalog::minion_conditions::record_castle_haunt_summon(state, id.into(), unit.sq);
        crate::catalog::minion_entry::on_minion_summoned(state, id.into());
        Some(id.into())
    }
}

pub(crate) fn entry_unit(state: &GameState, card: CardId, owner: PlayerId, controller: PlayerId, dest: Loc) -> Unit {
    let def = card.def();
    let marks = def.keywords.entry_marks();
    let mut unit = Unit {
        // "All enter the realm tapped" includes the minion with the ability (FAQ, Saint of Redemption).
        tapped: card.removes_evil() || state.saint_redeems_minions(),
        entered_turn: state.turn,
        stealth: marks.stealth,
        ward: marks.ward,
        footprint: crate::ecs::geometry::Footprint::for_entry(card),
        burrowed_safely: matches!(card.summon_modifier(), Some(UndergroundAmbush { safe: true, .. }))
            && dest.region == Region::Underground,
        ..Unit::new(card, owner, controller, dest)
    };
    let court_disables = !state.court_disables.is_empty();
    crate::courts::apply_to_unit(&mut unit, court_disables);
    unit
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct EntryBatch {
    // Several units can enter the same square in one event.
    pending: smallvec::SmallVec<[u16; 8]>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    site_order: Option<Box<crate::resolution::arrival_order::Orders>>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    sites_captured: bool,
    /// The entrants' own Stealth, Ward and Lance, while the other player's triggers resolve.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "smallvec::SmallVec::is_empty"))]
    held_marks: smallvec::SmallVec<[entry_marks::HeldMarks; 1]>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    grouped: Option<std::num::NonZeroU32>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    dawn: Option<(PlayerId, smallvec::SmallVec<[u16; 5]>)>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    arrival: Option<Arrival>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    spell: Option<(CardId, PlayerId)>,
    #[cfg_attr(feature = "ecs-replay", serde(skip))]
    frame: Option<FrameId>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    finish: Option<AfterEntry>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    aura_expiry: Option<(crate::aura_expiry::Landing, u16)>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    site_genesis_parent: Option<Box<crate::ecs::site_genesis::SiteGenesis>>,
    /// An outer entry that resumes once this nested batch has finished.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    after: Option<Box<(EntryBatch, Option<Arrival>)>>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Arrival {
    pub(crate) id: u16,
    pub(crate) loc: Loc,
}

pub(crate) use entry_marks::has as gained_marks;

impl Arrival {
    fn finish<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        grouped: u32,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> bool {
        use crate::movement::PrintedSiteMovement;
        if state.phase == Phase::Over {
            return false;
        }
        let Some(index) = state.unit_index(self.id) else { return false };
        let unit = state.units[index];
        if (unit.sq, unit.region) != (self.loc.sq, self.loc.region) {
            // Its own Genesis moved it on. It was still the first to enter a Dark Alley.
            if state.site_modifiers.dark_alley_first.contains(&(self.loc.sq, self.id)) {
                crate::catalog::site_modifiers::hide_first_entrant(state, self.id, self.loc.sq);
            }
            return false;
        }
        let Some(site) = state.sites[usize::from(self.loc.sq)].filter(|site| !site.is_rubble) else {
            return false;
        };
        // The cards that watch for an entry always have a window, which sees the realm as the minion entered it.
        match crate::movement::fire_printed_site_movement::<TRACE, R>(
            state,
            site,
            crate::movement::SiteVisit::entry(
                self.id,
                self.loc,
                grouped & crate::grid::bit(site.sq) == 0,
            )
            .only(crate::movement::Acting::Site),
            registry,
            trace,
        ) {
            PrintedSiteMovement::Damage => true,
            PrintedSiteMovement::Immediate => {
                check_state_based_with::<TRACE, R>(state, registry, trace);
                false
            }
            PrintedSiteMovement::None => false,
        }
    }
}

impl EntryBatch {
    pub(crate) fn pursuit_purpose(&self, player: PlayerId) -> Option<crate::engine::ChoicePurpose> {
        crate::resolution::arrival_order::pursuit_purpose(&self.site_order.as_ref()?[usize::from(player)])
    }

    pub(crate) fn after_site_genesis(mut self, genesis: Box<crate::ecs::site_genesis::SiteGenesis>) -> Self {
        self.site_genesis_parent = Some(genesis);
        self
    }

    pub(crate) fn has_ordered_sites(&self) -> bool {
        self.site_order.is_some()
    }

    /// Resume `outer` after this batch finishes, so a minion summoned during
    /// a Genesis runs its own entry before the summoner's remaining triggers.
    pub(crate) fn then_resume(mut self, outer: Box<(EntryBatch, Option<Arrival>)>) -> Self {
        Self::append_parent(&mut self.after, outer);
        self
    }

    /// A nested Genesis can have already parked its own batch on the prompt.
    /// Preserve every caller and resume the innermost entry first.
    pub(crate) fn append_parent(
        mut pending: &mut Option<Box<(EntryBatch, Option<Arrival>)>>,
        outer: Box<(EntryBatch, Option<Arrival>)>,
    ) {
        while let Some(inner) = pending {
            pending = &mut inner.0.after;
        }
        *pending = Some(outer);
    }

    pub(crate) fn finish_canceled(&self, state: &mut GameState) {
        if let Some((card, owner)) = self.spell {
            state.put_in_cemetery(owner, card);
        }
        if let Some(outer) = &self.after {
            outer.0.finish_canceled(state);
        }
    }

    pub(crate) fn check_charge_after_genesis(&mut self, player: PlayerId) {
        self.dawn = Some((player, self.pending.iter().copied().collect()));
    }

    /// Draw once every entry has finished.
    pub(crate) fn draw_after_entry(&mut self, player: PlayerId, count: u8) {
        debug_assert!(self.finish.is_none());
        self.finish = Some(AfterEntry::DrawSpells { player, count });
    }

    /// Put the spell in its cemetery once every entry has finished.
    pub(crate) fn finishing(mut self, spell: Option<(CardId, PlayerId)>) -> Self {
        self.spell = spell;
        self
    }

    pub(crate) fn for_spell(spell: Option<(CardId, PlayerId)>) -> Self {
        Self { spell, ..Self::default() }
    }

    pub(crate) fn flip_after_entry(&mut self, id: u16) {
        debug_assert!(self.finish.is_none());
        self.finish = Some(AfterEntry::Flip(id));
    }

    pub(crate) fn banish_after_entry(&mut self, id: u16) {
        debug_assert!(self.finish.is_none());
        self.finish = Some(AfterEntry::Banish(id));
    }

    pub(crate) fn push(&mut self, id: u16) {
        self.pending.push(id);
    }

    // Keep the arrival and the rest of the batch together through every
    // interruption of a strike. Resumption starts after Genesis.
    fn pause_for_strike(&mut self, state: &mut GameState) -> bool {
        if !crate::damage::scripted::wait_for_choice(state) {
            return false;
        }
        let batch = std::mem::take(self);
        crate::resolution::death::attach_caller(
            state, batch.frame, crate::resolution::death::Continuation::SummonEntries(batch),
        );
        true
    }

    /// Hand off the rest of the entry batch to the interrupted effect.
    /// An ordered trigger already owns its arrival through the captured order.
    fn defer_after_trigger<const TRACE: bool, R: ScriptRegistry>(
        self,
        arrival: Option<Arrival>,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> Option<Self> {
        if let Some(crate::damage::scripted::Return::Sacrifice { entry, .. }) =
            crate::damage::scripted::pending_return(state)
        {
            debug_assert!(entry.is_none());
            *entry = Some(Box::new((self, arrival)));
            return None;
        }
        if let Some(search) = state.pending_search
            .as_deref_mut()
            .and_then(crate::ecs::program::SearchDecision::search)
        {
            Self::append_parent(&mut search.entry, Box::new((self, arrival)));
            return None;
        }
        if let Some(prompt) = state.minion_entry.prompt.as_mut() {
            prompt.defer_entry(self, arrival);
            return None;
        }
        if let Some(genesis) = state.stealth_genesis.as_mut() {
            genesis.defer_entry(self, arrival);
            return None;
        }
        if let Some(stitch) = state.stitching.back_mut() {
            stitch.defer_entry(self, arrival);
            return None;
        }
        if let Some(frame) = state.buried_magic.last_mut().filter(|f| f.choice.is_some()) {
            Self::append_parent(&mut frame.entry, Box::new((self, arrival)));
            return None;
        }
        if state.minion_turn_choices.prompt.is_some() {
            crate::catalog::minion_turn_choices::defer_entry(state, self, arrival);
            return None;
        }
        if crate::catalog::genesis_zones::holds(state) {
            crate::catalog::genesis_zones::defer_entry::<TRACE, R>(state, self, arrival, registry, trace);
            return None;
        }
        if state.minion_triggers.prompt.is_some() {
            crate::catalog::minion_triggers::defer_entry(state, self, arrival);
            return None;
        }
        if state.minion_drags.prompt.is_some() {
            crate::catalog::minion_drags::defer_entry(state, self, arrival);
            return None;
        }
        if state.minion_flights.prompt.is_some()
            || matches!(
                state.death_flow.as_ref().and_then(|flow| flow.logical_continuation()),
                Some(crate::resolution::death::Continuation::ForcedMovement(step)) if arrival.is_some_and(|a| step.awaits_entry(a.id))
            )
        {
            crate::catalog::minion_flights::defer_entry(state, self, arrival);
            return None;
        }
        if let Some(genesis) = state.site_genesis.as_mut() {
            genesis.defer_entry(self, arrival);
            crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
            return None;
        }
        Some(self)
    }

    pub(crate) fn after_genesis<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        arrival: impl Into<Option<Arrival>>,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        self.arrival = arrival.into();
        if self.pause_for_strike(state) {
            return;
        }
        check_state_based_with::<TRACE, R>(state, registry, trace);
        self.resume::<TRACE, R>(state, registry, trace);
    }

    pub(crate) fn respond_site_order<const TRACE: bool, R: ScriptRegistry>(
        state: &mut GameState, player: PlayerId, action: Action, registry: &R, trace: &mut Vec<TraceHit>,
    ) -> Result<(), &'static str> {
        state.summon_site_order.as_mut().expect("pending summon order")
            .accept(player, &action).map_err(|_| "invalid summon trigger order")?;
        let (id, mut batch) = state.summon_site_order.take().expect("accepted summon order")
            .finish_with_id();
        batch.frame.get_or_insert(id);
        let orders = batch.site_order.as_mut().expect("declaring summon triggers");
        let order = &mut orders[usize::from(player)];
        if order.remaining().is_empty() {
            crate::resolution::arrival_order::bind(state, orders, player, action);
        } else {
            let purpose = crate::resolution::arrival_order::pursuit_purpose(order);
            order.choose(|trigger| trigger.action(purpose) == action).expect("accepted summon trigger");
        }
        batch.resume::<TRACE, R>(state, registry, trace);
        Ok(())
    }

    fn wait_for_site_damage(&mut self, state: &mut GameState) -> bool {
        if crate::resolution::death::executing_wave(state) {
            let batch = std::mem::take(self);
            crate::resolution::death::attach_caller(
                state, batch.frame, crate::resolution::death::Continuation::SummonEntries(batch),
            );
            return true;
        }
        crate::resolution::death::wait_for_arrival(state)
    }

    /// Finish a summon effect, including one that placed nothing.
    pub(crate) fn settle<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if self.pending.is_empty() {
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        self.resume::<TRACE, R>(state, registry, trace);
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if !self.sites_captured {
            self.sites_captured = true;
            let entrants: smallvec::SmallVec<[(u16, u32); 8]> = self.pending.iter()
                .filter_map(|&id| Some((id, crate::ecs::geometry::occupied_squares(&state.units[state.unit_index(id)?]))))
                .collect();
            crate::catalog::site_modifiers::note_first_entrants(state, entrants);
            let (orders, grouped) = crate::resolution::arrival_order::capture(state, &self.pending, registry);
            self.grouped = std::num::NonZeroU32::new(grouped);
            if let Some(orders) = orders {
                if !orders[usize::from(1 - state.active_player)].remaining().is_empty() {
                    self.held_marks = self.pending.iter().filter_map(|&id| entry_marks::hold(state, id)).collect();
                }
                self.site_order = Some(Box::new(orders));
                let entrants = std::mem::take(&mut self.pending);
                for id in entrants.iter().copied().filter(|&id| state.unit_index(id).is_none()) {
                    self.pending.push(id);
                }
            }
        }
        while (self.arrival.is_some() || !self.pending.is_empty() || self.site_order.is_some() || self.spell.is_some() || self.dawn.is_some() || self.finish.is_some() || self.aura_expiry.is_some() || self.site_genesis_parent.is_some() || self.after.is_some())
            && state.phase != Phase::Over
        {
            // A child can yield for a death scan without asking a player.
            // Finish it before resolving the next arrival.
            if state.death_flow.is_some()
                || crate::resolution::death::local_caller_pending(state)
                || ((state.site_triggers.prompt.is_some()
                    || state.permanent_actions.prompt.is_some()
                    || crate::revelation::player(state).is_some())
                    && crate::resolution::death::wait_for_arrival(state))
            {
                self.frame.get_or_insert_with(|| {
                    state.frame_ids.allocate_frame().expect("available summon entry frame ID")
                });
                crate::resolution::death::attach_caller(
                    state,
                    self.frame,
                    crate::resolution::death::Continuation::SummonEntries(self),
                );
                return;
            }
            if crate::resolution::draw::pending(state).is_some() {
                crate::resolution::draw::defer(state, crate::resolution::draw::FollowUp::SummonEntries(self));
                return;
            }
            if let Some(prompt) = state.random_prompt.as_mut() {
                prompt.defer_entries(self);
                return;
            }
            if crate::movement::pursuit::interrupts_entry(state) {
                crate::movement::pursuit::hold_entries(state, self);
                return;
            }
            if let Some(orders) = self.site_order.as_mut() {
                let active = state.active_player;
                let decision = crate::resolution::arrival_order::order_choices(state, orders)
                    .or_else(|| crate::resolution::arrival_order::next_targets(state, orders));
                if let Some((player, offers)) = decision {
                    state.summon_site_order = Some(Box::new(crate::ecs::prompt::PromptFrame::open(
                        state, player, self, offers,
                    )));
                    return;
                }
                let mut trigger = orders[usize::from(1 - active)].next_declared();
                if trigger.is_none() {
                    // Of their own triggers, a player gives the marks first.
                    for held in std::mem::take(&mut self.held_marks) {
                        held.grant(state);
                    }
                    trigger = orders[usize::from(active)].next_declared();
                }
                if let Some(trigger) = trigger {
                    if trigger.run::<TRACE, R>(state, registry, trace)
                        && self.wait_for_site_damage(state)
                    {
                        continue;
                    }
                    let Some(batch) = self.defer_after_trigger::<TRACE, R>(None, state, registry, trace) else {
                        return;
                    };
                    self = batch;
                    if self.pause_for_strike(state) {
                        return;
                    }
                    if crate::resolution::draw::pending(state).is_none() && state.random_prompt.is_none() {
                        check_state_based_with::<TRACE, R>(state, registry, trace);
                    }
                } else {
                    self.site_order = None;
                }
            } else if let Some(arrival) = self.arrival.take() {
                if arrival.finish::<TRACE, R>(state, self.grouped.map_or(0, |mask| mask.get()), registry, trace) && self.wait_for_site_damage(state) {
                    continue;
                }
            } else if !self.pending.is_empty() {
                let id = self.pending.remove(0);
                if let Some(aura) = state.auras.iter().find(|aura| aura.id == id).copied() {
                    crate::ecs::forms::finish_effect_aura::<TRACE, R>(state, aura, registry, trace);
                } else if let Some(artifact) = state.artifacts.iter().find(|artifact| artifact.id == id).copied() {
                    crate::casting::artifact::finish_copy::<TRACE, R>(state, artifact, registry, trace);
                } else if let Some(arrival) = begin_minion_entry::<TRACE, R>(state, id, registry, trace) {
                    let Some(batch) = self.defer_after_trigger::<TRACE, R>(Some(arrival), state, registry, trace) else {
                        return;
                    };
                    self = batch;
                    self.arrival = Some(arrival);
                    if self.pause_for_strike(state) {
                        return;
                    }
                    check_state_based_with::<TRACE, R>(state, registry, trace);
                }
            } else if let Some(effect) = self.finish.take() {
                if effect.apply::<TRACE>(state, trace) {
                    check_state_based_with::<TRACE, R>(state, registry, trace);
                }
            } else {
                if let Some((player, ids)) = self.dawn.take()
                    && state.avatar_of(player).is_some_and(|avatar| avatar.deaths_door)
                {
                    for id in ids {
                        if let Some(index) = state.unit_index(id)
                            && !state.unit_cannot_be_modified(&state.units[index])
                        {
                            state.units[index].extra_keywords.0 |= Keywords::CHARGE;
                        }
                    }
                }
                if let Some((card, owner)) = self.spell.take() {
                    state.put_in_cemetery(owner, card);
                }
                if let Some((landing, id)) = self.aura_expiry.take() {
                    landing.after_entry::<TRACE, R>(state, Some(id), registry, trace);
                }
                if let Some(genesis) = self.site_genesis_parent.take() {
                    state.site_genesis = Some(genesis);
                    crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
                    return;
                }
                if let Some(outer) = self.after.take() {
                    let (batch, arrival) = *outer;
                    batch.after_genesis::<TRACE, R>(arrival, state, registry, trace);
                    return;
                }
            }
        }
        if state.phase == Phase::Over {
            self.finish_canceled(state);
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct SummonSitesFrame {
    id: FrameId,
    decision: DecisionId,
}

/// A mask and a cardinality describe the entire frozen site-choice domain.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct SummonSitesChoice {
    pub(crate) player: PlayerId,
    source: CardId,
    destinations: u32,
    count: u32,
    token: CardId,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    spell: Option<(CardId, PlayerId)>,
    frame: SummonSitesFrame,
}

impl SummonSitesChoice {
    fn selected(self, player: PlayerId, action: Action) -> Option<u32> {
        let Action::ChooseSites { sites: SiteSelection::Subset(sites) } = action else { return None };
        (player == self.player && sites & !self.destinations == 0 && sites.count_ones() == self.count)
            .then_some(sites)
    }

    pub(crate) fn source_for(self, player: PlayerId, action: Action) -> Option<CardId> {
        self.selected(player, action).map(|_| self.source)
    }

    pub(crate) fn actions(self, player: PlayerId, out: &mut Vec<Action>) {
        if player != self.player {
            return;
        }
        let mut subset = self.destinations;
        while subset != 0 {
            if subset.count_ones() == self.count {
                out.push(Action::ChooseSites { sites: SiteSelection::Subset(subset) });
            }
            subset = (subset - 1) & self.destinations;
        }
    }

    pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
        state: &mut GameState,
        PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
    ) -> Result<(), &'static str> {
        let choice = state.summon_sites.as_ref().expect("summon site choice pending");
        let sites = choice.selected(player, action).ok_or("illegal summon site choice")?;
        let choice = state.summon_sites.take().expect("accepted summon site choice");
        let token = choice.token;
        place_tokens::<TRACE, R>(state, player, sites, token, choice.into_batch(), registry, trace);
        Ok(())
    }

    fn into_batch(self) -> EntryBatch {
        let SummonSitesFrame { id, decision: _accepted } = self.frame;
        EntryBatch {
            spell: self.spell,
            frame: Some(id),
            ..EntryBatch::default()
        }
    }
}

pub(crate) fn sites_bordering_enemy(state: &GameState, player: PlayerId, diagonal: bool) -> u32 {
    let own = state.site_owner_mask(player);
    let mut enemies = state.site_owner_mask(1 - player);
    let wrap = state.edges_connected();
    let mut borders = 0;
    while enemies != 0 {
        let sq = enemies.trailing_zeros() as u8;
        enemies &= enemies - 1;
        borders |= if diagonal { nearby_mask(sq, wrap) } else { adjacent_mask(sq, wrap) };
    }
    borders & own
}

pub(crate) fn summon_tokens_at_sites<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    mut borders: u32,
    token: CardId,
    spell: Option<(CardId, PlayerId)>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let player = ctx.controller;
    let legal = crate::casting::minion::effect_locations(state, player, token, &state.terrain_masks());
    let mut destinations = borders & legal[Region::Surface as usize];
    while borders != 0 {
        let sq = borders.trailing_zeros() as u8;
        borders &= borders - 1;
        if order_banishes(
            state,
            token,
            player,
            Loc {
                sq,
                region: Region::Surface,
            },
        ) {
            destinations &= !bit(sq);
        }
    }
    let tax = u16::from(mock_court_cost(state, token));
    let total = destinations.count_ones();
    let capacity = state.remaining_unit_slots() as u32;
    let affordable = u32::from(
        state
            .available_mana(player)
            .checked_div(tax)
            .unwrap_or(u16::MAX),
    );
    let count = total.min(affordable).min(capacity);
    if count != 0 && count < total {
        let ids = &mut state.frame_ids;
        let frame = SummonSitesFrame {
            id: ids.allocate_frame().expect("available summon site frame ID"),
            decision: ids.allocate_decision().expect("available summon site decision ID"),
        };
        state.summon_sites = Some(SummonSitesChoice {
            player,
            source: ctx.source_card,
            destinations,
            count,
            token,
            spell,
            frame,
        });
    } else {
        let batch = EntryBatch { spell, ..EntryBatch::default() };
        let sites = if count == total { destinations } else { 0 };
        place_tokens::<TRACE, R>(state, player, sites, token, batch, registry, trace);
    }
}

fn place_tokens<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    mut sites: u32,
    token: CardId,
    mut entered: EntryBatch,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    while sites != 0 {
        let sq = sites.trailing_zeros() as u8;
        sites &= sites - 1;
        let dest = Loc {
            sq,
            region: Region::Surface,
        };
        if let Some(id) = enter_in_batch(state, token, player, dest, false) {
            entered.push(id);
            if TRACE {
                trace.push(TraceHit {
                    card: token,
                    controller: player,
                    hook_kind: HookKind::TokenPlacement { dest },
                });
            }
        }
    }
    entered.settle::<TRACE, R>(state, registry, trace);
}

#[test]
fn cancelled_entries_only_banish_cards_already_removed_from_their_zone() {
    let deck = || crate::engine::DeckSpec {
        avatar: crate::cards::card_by_name("Sorcerer").unwrap(),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    };
    let mut state = crate::engine::create_game([deck(), deck()], 1);
    let dest = Loc { sq: 7, region: Region::Surface };
    let card = crate::cards::card_by_name("Mimic").unwrap();
    state.players[1].cemetery.push(card);
    let ctx = EffectCtx {
        source_card: card, source_unit: None, controller: 0, sq: dest.sq, region: dest.region,
        target_unit: None, target_sq: None,
    };
    let entries = [Origin::Cemetery(0), Origin::Hand, Origin::Collection, Origin::Spellbook]
        .map(|origin| EffectEntry::new(&state, origin, card, 1, 0, dest));
    EffectEntries::new(EntrySource::Effect(ctx), entries).cancel(&mut state);
    assert_eq!(state.players[1].cemetery.as_slice(), &[card]);
    assert_eq!(state.players[1].banished, [card; 3]);
    assert!(state.players[0].banished.is_empty());
}

#[test]
fn sacrifice_resumes_queued_entries_once_or_releases_custody_on_cancel() {
    use crate::engine::{Action, DamagePrevention};
    use crate::effects::{NoopRegistry, summon_token_at};
    let card = |name| crate::cards::card_by_name(name).unwrap();
    let deck = || crate::engine::DeckSpec {
        avatar: card("Sorcerer"), atlas: vec![], spellbook: vec![], collection: vec![],
    };
    let mut s = crate::engine::create_game([deck(), deck()], 1);
    s.phase = Phase::Main;
    let mut batch = EntryBatch::for_spell(Some((card("Knighthood"), 0)));
    for sq in [6, 13] {
        s.sites[sq] = Some(crate::state::Site::played(card("Valley"), 0, sq as u8));
        batch.push(summon_token_at(&mut s, "King Krakalak", 0, sq as u8, Region::Surface).unwrap());
    }
    let t = summon_token_at(&mut s, "Tufted Turtles", 1, 6, Region::Surface).unwrap();
    let slot = s.unit_index(t).unwrap();
    s.units[slot].ward = true;
    let first = batch.pending[0];
    batch.resume::<false, _>(&mut s, &NoopRegistry, &mut vec![]);
    assert!(s.summon_site_order.is_some());
    EntryBatch::respond_site_order::<false, _>(
        &mut s, 0, Action::OrderGenesis { unit_id: first }, &NoopRegistry, &mut vec![],
    ).unwrap();
    assert!(s.sites[6].unwrap().is_rubble && !s.sites[13].unwrap().is_rubble);
    let mut canceled = s.clone();
    canceled.phase = Phase::Over;
    canceled.scripted_damage.take().unwrap().cancel(&mut canceled);
    assert_eq!(canceled.players[0].cemetery.as_slice(), &[card("Valley"),card("Knighthood")]);
    assert!(!canceled.sites[13].unwrap().is_rubble);
    crate::damage::scripted::respond(&mut s, PromptReply::<false, _> {
            player: 1, action: Action::ChooseDamagePrevention { unit_id: t, effect: DamagePrevention::Ward }, registry: &NoopRegistry, trace: &mut vec![],
        }).unwrap();
    assert!(s.sites[13].unwrap().is_rubble);
    assert_eq!(s.players[0].cemetery.as_slice(), &[card("Valley"),card("Valley"),card("Knighthood")]);
    let mut again = EntryBatch::default();
    again.push(s.units.iter().find(|u| u.sq == 13).unwrap().id);
    again.resume::<false,_>(&mut s, &NoopRegistry, &mut vec![]);
    assert_eq!(s.players[0].cemetery.len(), 3);
}
