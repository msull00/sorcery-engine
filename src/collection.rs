use crate::generated_rule_permissions::CollectionAccessRule::*;
use crate::game::ActionError;
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::lifecycle::{
    ArtifactDestination, ArtifactOrder, UnitDestination, extract_unit_at, remove_artifact_at,
};
use crate::cards::{CardId, Keywords};
use crate::effects::{
    EffectCtx, HookKind, ScriptRegistry, TraceHit,
};
use crate::engine::{Action, PromptReply, CastSource, CastTarget, MinionCost, SiteTarget};
use crate::grid::{Loc, Region, bit};
use crate::summon::{EntryBatch, MinionEntry, order_banishes};
use crate::state::{Artifact, GameFormat, GameState, Phase, PlayerId, Site, Unit};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum AccessEffect {
    Rip { artifact: u16 },
    ReleaseHounds {
        spell: CardId,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
        owner: Option<PlayerId>,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
        copied: bool,
    },
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum CollectionPrompt {
    TransformSite {
        player: PlayerId,
        source: CardId,
        sq: u8,
        entered_at: u32,
        form: CardId,
    },
    AllowRip {
        owner: PlayerId,
        artifact: u16,
    },
    Access {
        player: PlayerId,
        effect: AccessEffect,
        cost: u8,
    },
    Draw {
        player: PlayerId,
    },
    CastMinion {
        player: PlayerId,
        source: CardId,
        destination: Loc,
        offering: Option<Offering>,
    },
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(untagged))]
pub(crate) enum Offering {
    Card(CardId, PlayerId),
    Token {},
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct ElderRuins {
    player: PlayerId,
    source: CardId,
    destination: Loc,
    offering: Offering,
}

impl ElderRuins {
    pub(crate) fn resume(self, state: &mut GameState) {
        let Self {
            player,
            source,
            destination,
            offering,
        } = self;
        let offering = Some(offering);
        let Some(SacrificeHereCast { minion, .. }) = source.collection_access() else { return };
        if state.phase != Phase::Over
            && can_offer_collection_cast(state, player, source, destination, minion)
        {
            open(
                state,
                CollectionPrompt::CastMinion {
                    player,
                    source,
                    destination,
                    offering,
                },
            );
        } else {
            bury_offering(state, offering);
        }
    }
}

impl AccessPayload for CollectionPrompt {
    fn source(self, _state: &GameState) -> Option<CardId> {
        match self {
            Self::TransformSite { source, .. } | Self::CastMinion { source, .. } => Some(source),
            _ => None,
        }
    }

    fn player(self) -> PlayerId {
        match self {
            Self::AllowRip { owner, .. } => owner,
            Self::Access { player, .. }
            | Self::TransformSite { player, .. }
            | Self::Draw { player }
            | Self::CastMinion { player, .. } => player,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if player != self.player() {
            return;
        }
        match self {
            Self::TransformSite { form, .. } => {
                offer(Action::ChooseCard { card: Some(form) });
                offer(Action::ChooseCard { card: None });
            }
            Self::AllowRip { .. } => {
                offer(Action::RespondToRip { concede: false });
                offer(Action::RespondToRip { concede: true });
            }
            Self::Access { .. } => {
                offer(Action::ChoosePayment { pay: true });
                offer(Action::ChoosePayment { pay: false });
            }
            Self::CastMinion {
                source,
                destination,
                offering,
                ..
            } => {
                for card in collection_minions(source) {
                    if !can_supply_minion(state, player, card) {
                        continue;
                    }
                    for caster in &state.units {
                        if state.can_cast_spells(player, caster) && state.permits_cast(caster, card) {
                            for cost in [MinionCost::NORMAL, MinionCost::MARKED] {
                                if collection_cast_cost(state, player, source, destination, card, caster, cost.use_mark).is_some() {
                                    offer(Action::CastSpell {
                                        source: CastSource::Collection(card),
                                        caster_id: caster.id,
                                        target: CastTarget::Minion { dest: destination, cost },
                                    });
                                }
                            }
                        }
                    }
                }
                if offering.is_none() || access_cost(state) != 0 {
                    offer(Action::DeclineCollectionCast);
                }
            }
            Self::Draw { .. } => {
                let collection = &state.players[player as usize].collection;
                for (index, &card) in collection.iter().enumerate() {
                    if !collection[..index].contains(&card) {
                        offer(Action::DrawFromCollection { card });
                    }
                }
            }
        }
    }
}

pub(crate) fn rip_available(state: &GameState, player: PlayerId, artifact: &Artifact) -> bool {
    matches!(artifact.card.collection_access(),Some(RipToDraw {require_control}) if !require_control || state.artifact_controller(artifact)==Some(player))
        && !state.artifact_silenced_by_acid_rain(artifact)
}

pub(crate) fn activate_rip<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    slot: usize,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let artifact = state.artifacts[slot];
    if !rip_available(state, player, &artifact) {
        return Err("artifact ability unavailable");
    }
    if artifact.owner == player {
        prepare_rip::<TRACE>(state, player, slot, trace);
    } else {
        open(state, CollectionPrompt::AllowRip {
            owner: artifact.owner,
            artifact: artifact.id,
        });
    }
    Ok(())
}

pub(crate) fn access_cost(state: &GameState) -> u8 {
    state.sites.iter().flatten().filter_map(|site| {
        let Tax {mana}=site.card.collection_access()? else {return None};
        (!site.is_rubble && !state.site_is_silenced(site.sq) && !state.acid_rain_at(site.sq)).then_some(mana)
    }).fold(0,u8::saturating_add)
}

fn prepare_rip<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    slot: usize,
    trace: &mut Vec<TraceHit>,
) {
    let cost = access_cost(state);
    let can_draw = !state.players[player as usize].collection.is_empty();
    if can_draw && cost != 0 && state.available_mana(player) >= u16::from(cost) {
        open(state, CollectionPrompt::Access {
            player,
            effect: AccessEffect::Rip {
                artifact: state.artifacts[slot].id,
            },
            cost,
        });
    } else {
        rip::<TRACE>(state, player, slot, can_draw && cost == 0, trace);
    }
}

fn rip<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    slot: usize,
    draw: bool,
    trace: &mut Vec<TraceHit>,
) {
    let artifact = remove_artifact_at(state, slot, ArtifactDestination::Banished, ArtifactOrder::Swap)
        .expect("ripped artifact must fit in its owner's banished pile");
    if TRACE {
        trace.push(TraceHit {
            card: artifact.card,
            controller: player,
            hook_kind: HookKind::Activate,
        });
    }
    if draw {
        open(state, CollectionPrompt::Draw { player });
    }
}

fn available_site_form(
    state: &GameState,
    player: PlayerId,
    sq: u8,
    form: CardId,
) -> Option<(u32, u8)> {
    let site = state.sites.get(usize::from(sq))?.as_ref()?;
    if crate::sites::rules::site_is_fixed(state, site)
        || !state.players[usize::from(player)].collection.contains(&form)
    {
        return None;
    }
    let cost = access_cost(state);
    (state.available_mana(player) >= u16::from(cost)).then_some((site.entered_at, cost))
}

/// The first instruction has resolved. Only the optional transformation
/// needs a collection card and pays an access cost.
pub(crate) fn offer_site_form(
    state: &mut GameState,
    player: PlayerId,
    source: CardId,
    sq: u8,
    form: CardId,
) {
    if let Some((entered_at, _)) = available_site_form(state, player, sq, form) {
        open(state, CollectionPrompt::TransformSite { player, source, sq, entered_at, form });
    }
}

fn open(state: &mut GameState, prompt: CollectionPrompt) {
    state.collection_prompt = Some(AccessPrompt::new(state, prompt));
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), ActionError> {
    let pending = state.collection_prompt.as_ref().expect("pending collection choice");
    let prompt = pending.payload();
    if player != pending.player() {
        return Err(ActionError::WrongPlayer("not the responding player"));
    }
    match (prompt, action) {
        (CollectionPrompt::TransformSite { sq, entered_at, form, .. }, Action::ChooseCard { card }) => {
            let cost = if let Some(selected) = card {
                let (_, cost) = available_site_form(state, player, sq, form)
                    .filter(|(stamp, _)| *stamp == entered_at && selected == form)
                    .ok_or(ActionError::InvalidChoice("site transformation unavailable"))?;
                Some(cost)
            } else {
                None
            };
            AccessPrompt::complete(&mut state.collection_prompt, player, action, "invalid site form")?;
            if let Some(cost) = cost {
                state.record_mana_spent(player, u16::from(cost));
                assert!(take_copy(state, player, form), "validated collection form");
                crate::ecs::identity::transform_site_from_zone(state, player, sq, form);
            }
        }
        (CollectionPrompt::AllowRip { artifact, .. }, Action::RespondToRip { concede }) => {
            if concede {
                AccessPrompt::complete(&mut state.collection_prompt, player, action, "resolve the collection ability first")?;
                state.phase = Phase::Over;
                state.winner = Some(1 - player);
            } else {
                let slot = state
                    .artifacts
                    .iter()
                    .position(|a| a.id == artifact)
                    .ok_or(ActionError::InvalidChoice("missing artifact"))?;
                AccessPrompt::complete(&mut state.collection_prompt, player, action, "resolve the collection ability first")?;
                prepare_rip::<TRACE>(state, state.active_player, slot, trace);
            }
        }
        (CollectionPrompt::Access { effect, cost, .. }, Action::ChoosePayment { pay }) => {
            match effect {
                AccessEffect::Rip { artifact } => {
                    let slot = state
                        .artifacts
                        .iter()
                        .position(|a| a.id == artifact)
                        .ok_or(ActionError::InvalidChoice("missing artifact"))?;
                    pay_access(state, player, action, cost, pay)?;
                    rip::<TRACE>(state, player, slot, pay, trace);
                }
                AccessEffect::ReleaseHounds { spell, owner, copied } => {
                    pay_access(state, player, action, cost, pay)?;
                    resolve_release_the_hounds::<TRACE, R>(
                        state, player, (spell, owner.unwrap_or(player)), copied, pay, registry, trace,
                    );
                }
            }
        }
        (CollectionPrompt::CastMinion { offering, .. }, Action::DeclineCollectionCast) => {
            if offering.is_some() && access_cost(state) == 0 {
                return Err(ActionError::InvalidChoice("Elder Ruins requires the cast"));
            }
            AccessPrompt::complete(&mut state.collection_prompt, player, action, "resolve the collection ability first")?;
            bury_offering(state, offering);
        }
        (
            CollectionPrompt::CastMinion {
                source,
                destination,
                offering,
                ..
            },
            Action::CastSpell {
                source: CastSource::Collection(card),
                caster_id,
                target: CastTarget::Minion { dest, cost: MinionCost { alternate: false, use_mark } },
            },
        ) if dest == destination => {
            let caster = state.unit_index(caster_id).ok_or(ActionError::InvalidChoice("no spellcaster"))?;
            if !collection_minions(source).any(|choice| choice == card) {
                return Err(ActionError::InvalidChoice("card is not offered by this site"));
            }
            if !state.can_cast_spells(player, &state.units[caster]) || !state.permits_cast(&state.units[caster], card) {
                return Err(ActionError::InvalidChoice("illegal spellcaster"));
            }
            if !can_supply_minion(state, player, card) {
                return Err(ActionError::InvalidChoice("collection cast unavailable"));
            }
            let quote = collection_cast_cost(state, player, source, destination, card, &state.units[caster], use_mark)
                .ok_or(ActionError::InvalidChoice("collection cast unavailable"))?;
            let entry = MinionEntry::prepare(state, card, player, player, destination)
                .map_err(|_| "invalid collection minion entry")?;
            AccessPrompt::complete(&mut state.collection_prompt, player, action, "collection cast unavailable")?;
            state.record_mana_spent(player, access_cost(state).into());
            quote.pay_cast(state, player, card);
            if use_mark {
                state.harbinger_used_turn[player as usize] = Some(state.turn);
            }
            assert!(supply_minion(state, player, card), "validated collection copy");
            crate::courts::record_spell_cast(state, player, card, Some(caster));
            crate::catalog::site_entry::record_ancient_thaw_cast(state, source, card, destination, player);
            let spell = crate::ecs::forms::Spell::Collection { entry, source, offering };
            crate::casting::reactions::collection::<TRACE, R>(state, player, caster_id, card, spell, registry, trace);
        }
        (CollectionPrompt::Draw { .. }, Action::DrawFromCollection { card }) => {
            let slot = state.players[player as usize]
                .collection
                .iter()
                .position(|&candidate| candidate == card)
                .ok_or(ActionError::InvalidChoice("card not in collection"))?;
            AccessPrompt::complete(&mut state.collection_prompt, player, action, "card not in collection")?;
            let p = &mut state.players[player as usize];
            let card = p.collection.remove(slot);
            p.reveal_back_into_hand(card);
        }
        _ => return Err(ActionError::InvalidChoice("resolve the collection ability first")),
    }
    Ok(())
}

fn pay_access(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
    cost: u8,
    pay: bool,
) -> Result<(), ActionError> {
    if pay && state.available_mana(player) < u16::from(cost) {
        return Err(ActionError::InsufficientResources("not enough mana to access collection"));
    }
    AccessPrompt::complete(&mut state.collection_prompt, player, action, "resolve the collection ability first")?;
    if pay {
        state.record_mana_spent(player, u16::from(cost));
    }
    Ok(())
}

fn hounds_destination(state: &GameState, player: PlayerId, hounds: CardId) -> Option<u8> {
    let avatar = state.avatar_of(player)?;
    let terrain = state.terrain_masks();
    let square = bit(avatar.sq);
    (avatar.region == Region::Surface
        && crate::casting::minion::effect_locations(state, player, hounds, &terrain)[Region::Surface as usize] & square != 0)
        .then_some(avatar.sq)
}

pub(crate) fn cast_release_the_hounds<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    spell: CardId,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(SummonAtAvatar { minion: hounds, .. }) = spell.collection_access() else { return };
    let can_summon = can_supply_minion(state, player, hounds)
        && hounds_destination(state, player, hounds).is_some();
    let cost = access_cost(state);
    if can_summon && cost > 0 && state.available_mana(player) >= u16::from(cost) {
        open(state, CollectionPrompt::Access {
            player,
            effect: AccessEffect::ReleaseHounds { spell, owner: (owner != player).then_some(owner), copied },
            cost,
        });
    } else {
        resolve_release_the_hounds::<TRACE, R>(
            state,
            player,
            (spell, owner),
            copied,
            can_summon && cost == 0,
            registry,
            trace,
        );
    }
}

fn resolve_release_the_hounds<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    spell: (CardId, PlayerId),
    copied: bool,
    access: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if TRACE {
        trace.push(TraceHit {
            card: spell.0,
            controller: player,
            hook_kind: HookKind::Cast,
        });
    }
    let Some(SummonAtAvatar { minion: hounds, count, charge }) = spell.0.collection_access() else {return};
    let mut entries = EntryBatch::for_spell((!copied).then_some(spell));
    if access && let Some(sq) = hounds_destination(state, player, hounds) {
        let dest = Loc { sq, region: Region::Surface };
        let blocked = order_banishes(state, hounds, player, dest);
        for _ in 0..count {
            let Ok(entry) = MinionEntry::prepare(state, hounds, player, player, dest) else {
                break;
            };
            if !supply_minion(state, player, hounds) {
                break;
            }
            let Some(id) = entry.enter_in_batch(state, blocked) else {
                continue;
            };
            entries.push(id);
            let index = state.unit_index(id).expect("summoned Hellhounds");
            if charge { state.units[index].temp_keywords.0 |= Keywords::CHARGE; }
            if TRACE {
                trace.push(TraceHit {
                    card: hounds,
                    controller: player,
                    hook_kind: HookKind::CollectionSummon,
                });
            }
        }
    }
    entries.resume::<TRACE, R>(state, registry, trace);
}

fn collection_minions(source: CardId) -> impl Iterator<Item = CardId> {
    let (single, rest): (_, &[CardId]) = match source.collection_access() {
        Some(SacrificeHereCast { minion, .. }) => (Some(minion), &[]),
        _ => (None, source.collection_genesis().map_or(&[], |(choices, _)| choices)),
    };
    single.into_iter().chain(rest.iter().copied())
}

/// Consume one physical copy, preserving the order of the remaining cards.
pub(crate) fn take_copy(state: &mut GameState, player: PlayerId, card: CardId) -> bool {
    let collection = &mut state.players[usize::from(player)].collection;
    let Some(slot) = collection.iter().position(|&candidate| candidate == card) else {
        return false;
    };
    collection.remove(slot);
    true
}

fn supply_minion(state: &mut GameState, player: PlayerId, card: CardId) -> bool {
    state.format == GameFormat::Limited || take_copy(state, player, card)
}

fn can_supply_minion(state: &GameState, player: PlayerId, card: CardId) -> bool {
    state.remaining_unit_slots() != 0
        && (state.format == GameFormat::Limited
            || state.players[player as usize].collection.contains(&card))
}

fn collection_cast_cost(
    state: &GameState,
    player: PlayerId,
    source: CardId,
    destination: Loc,
    card: CardId,
    caster: &crate::state::Unit,
    use_mark: bool,
) -> Option<crate::casting::minion::LocationQuote> {
    let def = card.def();
    let base = if matches!(source.collection_entry(),Some(crate::generated_rule_permissions::CollectionEntry::CastAlphaBeastHere {..})) {
        card.alpha_printing().map(|printing| printing.cost).or(def.cost)
    } else {
        def.cost
    };
    let cost = crate::casting::minion::cast_cost_with_base(state, player, card, caster, None, base.unwrap_or(0), None)?;
    let terrain = state.terrain_masks();
    let threshold_met = state.thresholds_of(player).meets(def.thresholds)
        || crate::catalog::artifacts_avatars::mix_ignores_threshold(state, caster.id, def);
    let mut quote = crate::casting::minion::quote_location(
        state, player, card, destination, &terrain, cost, threshold_met,
    )?;
    let discount = if use_mark { crate::casting::minion::marked_cast_discount(state, player) } else { 0 };
    quote.cost = quote.cost.saturating_sub(discount);
    let budget = crate::casting::costs::budget_after_access(state, player, access_cost(state).into())?;
    let square = bit(destination.sq);
    let locations = if use_mark {
        crate::casting::minion::marked_locations(
            state, player, card, state.site_owner_mask(player), &terrain,
        )
    } else {
        crate::casting::minion::locations(
            state, player, card, state.site_owner_mask(player), &terrain,
        )
    };
    (locations[destination.region as usize] & square != 0
        && budget >= quote.cost)
    .then_some(quote)
}

fn can_offer_collection_cast(state: &GameState, player: PlayerId, source: CardId, destination: Loc, card: CardId) -> bool {
    can_supply_minion(state, player, card) && state.units.iter().any(|caster| {
        collection_cast_cost(state, player, source, destination, card, caster, false).is_some()
            || collection_cast_cost(state, player, source, destination, card, caster, true).is_some()
    })
}

pub(crate) fn offer_genesis_cast<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some((minions, requirement)) = ctx.source_card.collection_genesis() else { return false };
    let player = ctx.controller;
    let destination = Loc {
        sq: ctx.sq,
        region: ctx.region,
    };
    if state.phase != Phase::Over
        && ctx.region == Region::Surface
        && state.sites[ctx.sq as usize].is_some_and(|site| {
            site.card == ctx.source_card
                && !site.is_rubble
                && !state.site_is_silenced(site.sq)
                && !state.acid_rain_at(site.sq)
        })
        && state.thresholds_of(player).meets(requirement)
        && minions.iter().any(|&card| {
            can_offer_collection_cast(state, player, ctx.source_card, destination, card)
        })
    {
        open(state, CollectionPrompt::CastMinion {
            player,
            source: ctx.source_card,
            destination,
            offering: None,
        });
        if TRACE {
            trace.push(TraceHit {
                card: ctx.source_card,
                controller: player,
                hook_kind: HookKind::Genesis,
            });
        }
    }
    true
}

fn elder_ruins_available(state: &GameState, site: &Site, player: PlayerId) -> bool {
    matches!(site.card.collection_access(),Some(SacrificeHereCast {..}))
        && site.controller == player
        && !site.is_rubble
        && !state.site_is_silenced(site.sq)
        && !state.acid_rain_at(site.sq)
}

fn elder_ruins_offering(state: &GameState, unit: &Unit, player: PlayerId, sq: u8) -> bool {
    !unit.is_avatar
        && !unit.marked_for_death
        && !state.unit_ignores_site_abilities(unit)
        && unit.controller == player
        && crate::ecs::geometry::occupied_squares(unit) & crate::grid::bit(sq) != 0
        && unit.region != Region::Void
}

pub(crate) fn offer_site_sacrifice(
    state: &GameState,
    player: PlayerId,
    site: &Site,
    out: &mut Vec<Action>,
) {
    if elder_ruins_available(state, site, player) {
        for unit in &state.units {
            if elder_ruins_offering(state, unit, player, site.sq) {
                out.push(Action::ActivateSite { sq: site.sq, target: SiteTarget::Offering(unit.id) });
            }
        }
    }
}

pub(crate) fn activate_site_sacrifice<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    sq: u8,
    offering_id: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let site = state
        .sites
        .get(sq as usize)
        .and_then(Option::as_ref)
        .filter(|site| elder_ruins_available(state, site, player))
        .ok_or("Elder Ruins ability unavailable")?;
    let source = site.card;
    let Some(SacrificeHereCast { submerged, .. })=source.collection_access() else {return Err("missing collection cast")};
    let index = state
        .unit_index(offering_id)
        .filter(|&slot| elder_ruins_offering(state, &state.units[slot], player, sq))
        .ok_or("illegal sacrifice")?;

    // Capture observers while the offering still carries its artifacts.
    // The physical card stays in escrow until the cast resolves.
    let copied_token = state.unit_is_copied_token(offering_id);
    let wave = crate::resolution::death::DeathWave::capture_escrowed_sacrifice(state, state.units[index], registry);
    let removed = extract_unit_at(state, index, UnitDestination::Escrow)
        .map_err(|_| "could not remove Elder Ruins offering")?;
    let continuation = ElderRuins {
        player,
        source,
        destination: Loc {
            sq,
            region: if submerged {Region::Underwater} else {Region::Surface},
        },
        offering: if copied_token {
            Offering::Token {}
        } else {
            Offering::Card(removed.physical_card(), removed.owner)
        },
    };
    if TRACE {
        trace.push(TraceHit {
            card: source,
            controller: player,
            hook_kind: HookKind::Activate,
        });
    }
    crate::resolution::death::settle_elder_ruins::<TRACE, R>(state, wave, continuation, registry, trace);
    Ok(())
}

pub(crate) fn bury_offering(state: &mut GameState, offering: Option<Offering>) {
    if let Some(Offering::Card(card, owner)) = offering
        && !card.def().is_token
    {
        state.put_in_cemetery(owner, card);
    }
}
