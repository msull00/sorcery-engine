//! Implementations for Artifacts and Avatars.

use crate::cards::{CardId, CardType, Rarity};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::effects::{HookKind, NoopRegistry, TraceHit, gain_life_from_artifact, lose_avatar_life, lose_life_to_artifact};
use crate::engine::{Action, CastSource, DeckChoice, Activation};
use crate::grid::Loc;
use crate::casting::permanent::PrivateSpell;
use crate::state::{Artifact, GameState, Phase, PlayerId, Unit};

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct CollectionAccess {
    /// Flame of the First Ones: sites (square, site entry stamp) where each flame has stopped.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    pub flame_stops: Vec<(u16, u8, u32)>,
    /// Flames whose site moved during this action. Being carried with a site isn't moving (Codex, Site).
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    flames_carried_by_site: Vec<(u16, Loc)>,
    /// Ancient Thaw casts awaiting their minion's entry.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    pub thaw_casts: Vec<(CardId, Loc, PlayerId, bool)>,
    /// Toolbox or Silver Bullet: the bearer may cast this collection spell.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub collection_grant: Option<(u16, CardId)>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub prompt: Option<AccessPrompt<CollectionPrompt>>,
}

impl CollectionAccess {
    pub(crate) const EMPTY: Self = Self {
        flame_stops: Vec::new(),
        flames_carried_by_site: Vec::new(),
        thaw_casts: Vec::new(),
        collection_grant: None,
        prompt: None,
    };
}

impl GameState {
    /// The spell selected for a bearer, until its cast or refusal is committed.
    pub fn pending_collection_spell(&self) -> Option<CardId> {
        self.collection_access.collection_grant.map(|(_, card)| card)
    }
}

impl CollectionAccess {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.flame_stops.is_empty()
            && self.flames_carried_by_site.is_empty()
            && self.thaw_casts.is_empty()
            && self.collection_grant.is_none()
            && self.prompt.is_none()
    }

    pub(crate) fn expire_end(&mut self) {
        self.thaw_casts.clear();
    }
}

// ---------------------------------------------------------------------------
// Interrogator
// ---------------------------------------------------------------------------

fn payment(state:&GameState,player:PlayerId)->Option<i16> {
    let avatar=state.avatar_of(player)?;
    if avatar.silenced || avatar.is_disabled(){return None}
    let cost=|card:CardId| match card.battle_rule(){
        Some(crate::generated_rule_permissions::BattleRule::DrawOnAvatarStrikeUnlessPaid{life})=>Some(life),
        _=>None
    };
    cost(avatar.card).or_else(|| {
        if !crate::abilities_layer::may_borrow(state,avatar){return None}
        crate::abilities_layer::granted(state,avatar).iter().copied().find_map(cost)
    })
}

/// Interrogator: the player who draws when `source` strikes `recipient`, if
/// the striker is an ally of an active Interrogator and the recipient is an
/// enemy Avatar. Strikes for zero damage still count.
pub(crate) fn interrogator_drawer(state: &GameState, source: u16, recipient: u16) -> Option<(PlayerId,i16)> {
    let striker = state.units[state.unit_index(source)?];
    let struck = state.units[state.unit_index(recipient)?];
    (struck.is_avatar
        && struck.controller != striker.controller
    ).then_some(())?;
    Some((striker.controller,payment(state,striker.controller)?))
}

/// The struck player may pay 3 life only while they still have 3 life.
pub(crate) fn can_pay_interrogator(state: &GameState, payer: PlayerId, life:i16) -> bool {
    state.phase != crate::state::Phase::Over
        && state
            .avatar_of(payer)
            .is_some_and(|avatar| !avatar.deaths_door && avatar.life >= life)
}

pub(crate) fn resolve_interrogation<const TRACE: bool>(
    state: &mut GameState,
    payer: PlayerId,
    life:i16,
    pay: bool,
    trace: &mut Vec<TraceHit>,
) {
    let drawer = 1 - payer;
    if TRACE && let Some(avatar) = state.avatar_of(drawer) {
        trace.push(TraceHit {
            card: avatar.card,
            controller: drawer,
            hook_kind: HookKind::Activate,
        });
    }
    if pay {
        lose_avatar_life(state, payer, life);
    } else {
        crate::resolution::draw::cards::<TRACE>(state, drawer, DeckChoice::Spellbook, 1, trace);
    }
}

// ---------------------------------------------------------------------------
// Flame of the First Ones
// ---------------------------------------------------------------------------

/// Called whenever units stop after a move. Each Flame carried by a stopped
/// unit that has not stopped at this site before heals its controller 1 and
/// makes the opponent lose 1 life.
fn drains_on_arrival(artifact:&Artifact)->bool {
    matches!(artifact.card.collection_access(),Some(crate::generated_rule_permissions::CollectionAccessRule::NewSiteDrain {..}))
}
fn active_drains(state:&GameState)->impl Iterator<Item=&Artifact>{
    state.artifacts.iter().filter(|artifact|drains_on_arrival(artifact) && !state.artifact_silenced_by_acid_rain(artifact))
}

pub(crate) fn on_units_stopped<const TRACE: bool>(
    state: &mut GameState,
    stops: &[(u16, Loc)],
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == crate::state::Phase::Over {
        return;
    }
    let moved: smallvec::SmallVec<[u16; 2]> = active_drains(state)
        .filter(|flame| {
            // A larger bearer can hold the flame on any of its squares.
            flame.carried_by.and_then(|bearer| state.live_unit(bearer)).is_some_and(|bearer| {
                stops.iter().any(|&(id, to)| id == bearer.id && (bearer.sq, bearer.region) == (to.sq, to.region))
            })
        })
        .map(|flame| flame.id)
        .collect();
    flames_stopped::<TRACE>(state, &moved, trace);
}

/// Positions before an action, including artifacts which can leave a bearer.
pub(crate) type FlameSquares = smallvec::SmallVec<[(u16, Loc, Option<u16>); 2]>;

pub(crate) fn flame_squares(state: &GameState) -> FlameSquares {
    state
        .artifacts
        .iter()
        .filter(|artifact| drains_on_arrival(artifact))
        .map(|artifact| (artifact.id, Loc { sq: artifact.sq, region: artifact.region }, artifact.carried_by))
        .collect()
}

/// A Flame keeps the sites it has stopped at when they move, and riding along isn't a stop.
pub(crate) fn on_sites_moved(state: &mut GameState, destinations: &[Option<u8>; crate::grid::NUM_SQUARES]) {
    for (_, sq, _) in &mut state.collection_access.flame_stops {
        *sq = destinations[usize::from(*sq)].unwrap_or(*sq);
    }
    let carried: Vec<_> = flame_squares(state).into_iter()
        .filter(|(_, at, _)| destinations.contains(&Some(at.sq)))
        .map(|(id, at, _)| (id, at))
        .collect();
    state.collection_access.flames_carried_by_site.extend(carried);
}

/// A loose move, pickup or detachment can change locations independently.
/// Stops while attached to the same bearer go through
/// `on_units_stopped`.
pub(crate) fn after_action<const TRACE: bool>(state: &mut GameState, before: &FlameSquares, trace: &mut Vec<TraceHit>) {
    let carried = std::mem::take(&mut state.collection_access.flames_carried_by_site);
    if before.is_empty() {
        return;
    }
    let moved: smallvec::SmallVec<[u16; 2]> = before
        .iter()
        .filter(|&&(id, from, bearer)| {
            active_drains(state).any(|flame| {
                flame.id == id && (bearer.is_none() || flame.carried_by != bearer)
                    && (flame.sq, flame.region) != (from.sq, from.region)
                    && !carried.contains(&(id, Loc { sq: flame.sq, region: flame.region }))
            })
        })
        .map(|&(id, ..)| id)
        .collect();
    flames_stopped::<TRACE>(state, &moved, trace);
}

/// Each listed Flame heals its controller 1 and drains the opponent 1 once per site it has not
/// stopped at since entering the realm.
fn flames_stopped<const TRACE: bool>(state: &mut GameState, flames: &[u16], trace: &mut Vec<TraceHit>) {
    if state.phase == crate::state::Phase::Over {
        return;
    }
    let mut triggered = smallvec::SmallVec::<[(u16, PlayerId, crate::cards::CardId); 2]>::new();
    for flame in active_drains(state).filter(|flame| flames.contains(&flame.id)) {
        let Some(site) = state.sites[usize::from(flame.sq)] else {
            continue;
        };
        if state
            .collection_access
            .flame_stops
            .iter()
            .any(|&(id, sq, stamp)| id == flame.id && sq == site.sq && stamp == site.entered_at)
        {
            continue;
        }
        let controller = state.artifact_controller(flame).unwrap_or(flame.controller);
        triggered.push((flame.id, controller, flame.card));
    }
    // The non-active player's triggers resolve first.
    let active = state.active_player;
    triggered.sort_unstable_by_key(|&(id, controller, _)| (controller == active, id));
    for (flame_id, controller, card) in triggered {
        let Some(flame) = state.artifacts.iter().find(|a| a.id == flame_id).copied() else { continue };
        let Some(site) = state.sites[usize::from(flame.sq)] else { continue };
        state.collection_access.flame_stops.push((flame_id, site.sq, site.entered_at));
        if TRACE {
            trace.push(TraceHit {
                card,
                controller,
                hook_kind: HookKind::Activate,
            });
        }
        if let Some(crate::generated_rule_permissions::CollectionAccessRule::NewSiteDrain {heal,loss})=card.collection_access(){
            gain_life_from_artifact(state, controller, heal);
            lose_life_to_artifact(state, 1 - controller, loss);
        }
    }
}

// ---------------------------------------------------------------------------
// Prompts
// ---------------------------------------------------------------------------

/// Choices owned by artifacts and sites.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum CollectionPrompt {
    /// Toolbox (Ordinary) or Silver Bullet (Exceptional): choose a collection spell for `bearer`.
    CollectionSpell {
        player: PlayerId,
        bearer: u16,
        exceptional: bool,
    },
    /// Cast the chosen collection spell with `bearer`, or decline.
    CollectionCast {
        player: PlayerId,
        bearer: u16,
        card: CardId,
    },
}

impl AccessPayload for CollectionPrompt {
    fn player(self) -> PlayerId {
        match self {
            Self::CollectionSpell { player, .. } | Self::CollectionCast { player, .. } => player,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if player != self.player() {
            return;
        }
        match self {
            Self::CollectionSpell { exceptional, .. } => {
                let rarity = if exceptional { Rarity::Exceptional } else { Rarity::Ordinary };
                let collection = &state.players[usize::from(player)].collection;
                for (index, &card) in collection.iter().enumerate() {
                    if collection[..index].contains(&card) {
                        continue;
                    }
                    let def = card.def();
                    if def.rarity == rarity && def.card_type != CardType::Site {
                        offer(Action::DrawFromCollection { card });
                    }
                }
                offer(Action::DeclineCollectionCast);
            }
            Self::CollectionCast { bearer, card, .. } => {
                let mut casts = Vec::new();
                crate::casting::permanent::offer_alternatives(state, player, &NoopRegistry, &mut casts);
                let Some(index) = crate::casting::permanent::private_spells(state, bearer)
                    .position(|(_, spell)| spell.card == card)
                else {
                    offer(Action::DeclineCollectionCast);
                    return;
                };
                for action in casts {
                    let (source, caster_id) = match action {
                        Action::CastSpell { source, caster_id, .. }
                        | Action::CastSpellFrom { source, caster_id, .. } => (source, caster_id),
                        _ => continue,
                    };
                    if caster_id == bearer && source == CastSource::Private(index) {
                        offer(action);
                    }
                }
                offer(Action::DeclineCollectionCast);
            }
        }
    }
}

pub(crate) fn prompt_pending(state: &GameState) -> bool {
    state.collection_access.prompt.is_some()
}

fn open_prompt(state: &mut GameState, prompt: CollectionPrompt) {
    state.collection_access.prompt = Some(AccessPrompt::new(state, prompt));
}

pub(crate) fn cancel_prompt(state: &mut GameState) {
    if let Some(prompt) = state.collection_access.prompt.take()
        && let CollectionPrompt::CollectionCast { player, bearer, card } = prompt.payload()
    {
        return_collection_spell(state, player, bearer, card);
    }
}

/// Resolve a effect choice. A returned action is a cast the caller must run
/// through the ordinary declaration path.
pub(crate) fn respond<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
    trace: &mut Vec<TraceHit>,
) -> Result<Option<Action>, &'static str> {
    let payload = AccessPrompt::take_reply(
        &mut state.collection_access.prompt, player, action,
        "no effect choice pending", "invalid effect choice",
    )?;
    match (payload, action) {
        (CollectionPrompt::CollectionSpell { .. }, Action::DeclineCollectionCast) => Ok(None),
        (CollectionPrompt::CollectionSpell { player, bearer, .. }, Action::DrawFromCollection { card }) => {
            let collection = &mut state.players[usize::from(player)].collection;
            let slot = collection.iter().position(|&c| c == card).ok_or("card not in collection")?;
            collection.remove(slot);
            if TRACE {
                trace.push(TraceHit { card, controller: player, hook_kind: HookKind::CollectionCast });
            }
            state.private_spells.push(PrivateSpell { caster: bearer, owner: player, card });
            state.collection_access.collection_grant = Some((bearer, card));
            open_prompt(state, CollectionPrompt::CollectionCast { player, bearer, card });
            Ok(None)
        }
        (CollectionPrompt::CollectionCast { player, bearer, card }, Action::DeclineCollectionCast) => {
            return_collection_spell(state, player, bearer, card);
            Ok(None)
        }
        (CollectionPrompt::CollectionCast { .. }, action) => Ok(Some(action)),
        _ => Err("invalid effect choice"),
    }
}

/// After a forwarded collection cast, the bearer's permission ends. An
/// uncast spell goes back to the collection.
pub(crate) fn finish_forwarded_cast(state: &mut GameState, player: PlayerId) {
    if let Some((bearer, card)) = state.collection_access.collection_grant {
        return_collection_spell(state, player, bearer, card);
    }
}

fn return_collection_spell(state: &mut GameState, player: PlayerId, bearer: u16, card: CardId) {
    state.collection_access.collection_grant = None;
    if let Some(slot) = state
        .private_spells
        .iter()
        .position(|spell| spell.caster == bearer && spell.card == card && spell.owner == player)
    {
        state.private_spells.remove(slot);
        state.players[usize::from(player)].collection.push(card);
    }
}

/// Toolbox and Silver Bullet let their bearer cast the chosen spell even if it
/// is not a Spellcaster.
pub(crate) fn collection_grant(state: &GameState, caster: u16, spell: Option<CardId>) -> bool {
    state
        .collection_access
        .collection_grant
        .is_some_and(|(bearer, card)| bearer == caster && spell.is_none_or(|spell| spell == card))
}

// ---------------------------------------------------------------------------
// Artifact abilities
// ---------------------------------------------------------------------------

fn collection_bearer(state: &GameState, player: PlayerId, artifact: &Artifact) -> Option<Unit> {
    if state.active_player != player
        || state.phase != Phase::Main
        || state.artifact_controller(artifact) != Some(player)
    {
        return None;
    }
    Some(state.units[state.unit_index(artifact.carried_by?)?])
}

fn can_cast(player: PlayerId, bearer: &Unit) -> bool {
    bearer.controller == player && !bearer.is_disabled() && !bearer.marked_for_death
}

pub(crate) fn offer_artifact_abilities(
    state: &GameState,
    player: PlayerId,
    artifact: &Artifact,
    exceptional: bool,
    mut emit: impl FnMut(Action),
) {
    let Some(bearer) = collection_bearer(state, player, artifact) else { return };
    // Silver Bullet gives its bearer the ability. Toolbox keeps its own,
    // though the optional cast still needs a bearer the player controls.
    if exceptional
        && !(can_cast(player, &bearer) && state.artifacts_modify(&bearer)
            && state.can_pay_tap_cost(&bearer))
    {
        return;
    }
    if can_cast(player, &bearer)
        && state.available_mana(player) < u16::from(crate::collection::access_cost(state))
    {
        return;
    }
    emit(Action::ActivateAbility {
        source_id: artifact.id,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
    });
}

pub(crate) fn activate_artifact_ability(
    state: &mut GameState,
    player: PlayerId,
    slot: usize,
    exceptional: bool,
) -> Result<(), &'static str> {
    let bearer = collection_bearer(state, player, &state.artifacts[slot]).ok_or("missing bearer")?;
    let cast = can_cast(player, &bearer);
    // Bureau of Occult Control: access is paid for in advance, apart from the spell's own cost.
    let access = if cast { u16::from(crate::collection::access_cost(state)) } else { 0 };
    if state.available_mana(player) < access {
        return Err("not enough mana to access collection");
    }
    crate::artifact_activation::sacrifice(state, slot)?;
    if exceptional {
        let index = state.unit_index(bearer.id).expect("validated bearer");
        state.units[index].tapped = true;
        state.units[index].begin_interaction();
    }
    if cast {
        state.record_mana_spent(player, access);
        open_prompt(state, CollectionPrompt::CollectionSpell { player, bearer: bearer.id, exceptional });
    }
    Ok(())
}
