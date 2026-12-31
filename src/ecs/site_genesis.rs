use smallvec::SmallVec;

use crate::cards::{CardId, CardType, Keywords};
use crate::resolution::death::{Continuation, attach_caller};
use crate::ecs::{driver::Driver, frame::FrameId, geometry, lifecycle::{NewEntity, SpawnPlan}};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, check_state_based_with};
use crate::generated_cards::{
    PaidToken, is_desert_site, reactivates_desert_genesis, site_genesis as printed_genesis, temporary_genesis_affinity,
};
use crate::grid::{Loc, Region, bit, nearby_mask};
use crate::damage::scripted as scripted_damage;
use crate::stackvec::StackVec;
use crate::state::{Artifact, GameState, Phase, PlayerId, Site, UNIT_CAPACITY};
use crate::summon::{Arrival, EntryBatch, MinionEntry};

fn site_genesis(card: CardId) -> Option<Rule> {
    match card.site_modifier_genesis() {
        Some(crate::sites::rules::SiteModifierGenesis::GrantAtopNearbyTargetUntilNextTurn { keywords }) =>
            Some(Rule::GrantAtopNearbyTargetUntilNextTurn { keywords }),
        _ => printed_genesis(card),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Rule {
    Scorch,
    GrantAtopNearbyTargetUntilNextTurn { keywords: u32 },
    BreakWards,
    ProtectNearby,
    NextCast(crate::casting::destination_grant::SiteFilter),
    PaidToken(PaidToken),
    Bloom,
    SwapSites { card: CardId, diagonal: bool },
    AirSpellcaster { air:u8, discount:u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Occurrence {
    // Only printing equality is needed here. Physical metadata stays on the site.
    card: u16,
    pub(crate) sq: u8,
    entered_at: u32,
}

impl From<Site> for Occurrence {
    fn from(site: Site) -> Self {
        Self {
            card: site.card.0,
            sq: site.sq,
            entered_at: site.entered_at,
        }
    }
}

impl Occurrence {
    pub(crate) fn at(card: CardId, sq: u8, entered_at: u32) -> Self {
        Self { card: card.0, sq, entered_at }
    }

    pub(crate) fn matches(self, site: &Site) -> bool {
        site.card.0 == self.card && site.entered_at == self.entered_at
            && (self.entered_at != 0 || site.sq == self.sq)
    }

    pub(crate) fn find(self, state: &GameState) -> Option<Site> {
        let same = |site: &Site| self.matches(site);
        state.sites[usize::from(self.sq)].filter(same).or_else(|| {
            // Imported fixtures can use a zero timestamp for multiple sites.
            (self.entered_at != 0)
                .then(|| state.sites.iter().flatten().copied().find(same))
                .flatten()
        })
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct NearbyProtection {
    pub(crate) source: Occurrence,
    pub(crate) controller: PlayerId,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct TokenChoice {
    source: Occurrence,
    kind: PaidToken,
    region: Option<Region>,
}

impl TokenChoice {
    fn places(self, state: &GameState, controller: PlayerId) -> impl Iterator<Item = Loc> {
        let site = self.source.find(state).filter(|site| !site.is_rubble && source_active(state, site));
        let terrain = state.terrain_masks();
        let card = self.kind.card();
        site.into_iter().flat_map(move |site| {
            let surface = Loc { sq: site.sq, region: Region::Surface };
            let depth = geometry::portion_location(site.sq, Loc { region: Region::Underground, ..surface }, terrain);
            [surface, depth].into_iter()
        }).filter(move |&at| {
            if state.available_mana(controller) == 0 || state.next_id == 0 {
                return false;
            }
            if card.def().card_type == CardType::Artifact {
                return state.remaining_artifact_slots() != 0;
            }
            let keywords = card.def().keywords;
            let region_ok = match at.region {
                Region::Surface => true,
                Region::Underground => terrain.all_minions_burrow || keywords.has(Keywords::BURROWING),
                Region::Underwater => keywords.has(Keywords::SUBMERGE),
                Region::Void => false,
            };
            region_ok && state.remaining_unit_slots() != 0
                && crate::casting::minion::summon_allowed(state, controller, card, at, &terrain)
        })
    }

    fn place(self, state: &mut GameState, controller: PlayerId) -> Option<u16> {
        let region = self.region.expect("accepted token placement");
        let dest = self.places(state, controller).find(|at| at.region == region)?;
        let card = self.kind.card();
        if card.def().card_type == CardType::Artifact {
            let artifact = Artifact {
                id: 0, card, owner: controller, controller, sq: dest.sq, region: dest.region,
                carried_by: None, tapped: false, facing: 0,
            };
            let plan = SpawnPlan::prepare(state, NewEntity::Artifact(artifact)).ok()?;
            assert!(state.pay_mana(controller, 1));
            plan.commit(state);
            return None;
        }

        let plan = MinionEntry::prepare(state, card, controller, controller, dest).ok()?;
        assert!(state.pay_mana(controller, 1));
        plan.enter(state)
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Trigger {
    source: Occurrence,
    rule: Rule,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Declared {
    trigger: Trigger,
    target: Option<Occurrence>,
}

enum Resolution {
    Skipped,
    Applied,
    Damage(EffectCtx, StackVec<(u16, i16), UNIT_CAPACITY>),
    OfferToken(TokenChoice),
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct EntryContinuation {
    batch: EntryBatch,
    arrival: Option<Arrival>,
}

/// Owns a single controller's Genesis batch from declaration through settlement.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct SiteGenesis {
    controller: PlayerId,
    remaining: SmallVec<[Trigger; 4]>,
    declared: SmallVec<[Declared; 4]>,
    announcing: Option<Trigger>,
    driver: Driver<(), Action, ()>,
    root: FrameId,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    entry: Option<EntryContinuation>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    token: Option<TokenChoice>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    after_movement: Option<Box<crate::movement::spell::AfterFire>>,
}

pub(crate) fn start<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let remaining = if let Some(crate::generated_rule_permissions::SiteExchange::OnEntry { diagonal }) = ctx.source_card.site_exchange() && ctx.source_unit.is_some()
    {
        state.sites[usize::from(ctx.sq)]
            .map(|site| Trigger {
                source: site.into(),
                rule: Rule::SwapSites { card: ctx.source_card, diagonal },
            })
            .into_iter()
            .collect()
    } else if reactivates_desert_genesis(ctx.source_card) {
        record::<TRACE>(ctx.source_card, ctx.controller, trace);
        let adjacent = nearby_mask(ctx.sq, state.edges_connected()) & !bit(ctx.sq);
        state
            .sites
            .iter()
            .flatten()
            .filter(|site| {
                adjacent & bit(site.sq) != 0
                    && site.controller == ctx.controller
                    && !site.replaceable_rubble()
                    && is_desert_site(site.card)
                    && source_active(state, site)
            })
            .filter_map(|&site| {
                let rule = site_genesis(site.card)
                    .or_else(|| temporary_genesis_affinity(site.card).map(|_| Rule::Bloom))?;
                Some(Trigger {
                    source: site.into(),
                    rule,
                })
            })
            .collect()
    } else if let Some(rule) = site_genesis(ctx.source_card)
        .or_else(|| ctx.source_card.site_caster_grant().map(|crate::generated_rule_permissions::SiteCasterGrant::ThisTurn { air, next_magic_discount }| Rule::AirSpellcaster { air, discount:next_magic_discount }))
    {
        let site = state.sites[usize::from(ctx.sq)].expect("new site");
        smallvec::smallvec![Trigger {
            source: site.into(),
            rule
        }]
    } else {
        return false;
    };
    if !remaining.is_empty() {
        let mut driver = Driver::from_ids(state.frame_ids);
        let root = driver.push(None, ()).expect("new site Genesis root");
        let flow = SiteGenesis {
            controller: ctx.controller,
            remaining,
            declared: SmallVec::new(),
            announcing: None,
            driver,
            root,
            entry: None,
            token: None,
            after_movement: None,
        };
        flow.checkpoint(state);
        state.site_genesis = Some(Box::new(flow));
    }
    true
}

pub(crate) fn desert_has_genesis(state: &GameState, site: &Site) -> bool {
    !site.replaceable_rubble()
        && is_desert_site(site.card)
        && source_active(state, site)
        && (site_genesis(site.card).is_some() || temporary_genesis_affinity(site.card).is_some())
}

pub(crate) fn start_desert<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    controller: PlayerId,
    source_card: CardId,
    sq: u8,
    after: crate::movement::spell::AfterFire,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(site) = state.sites[usize::from(sq)].filter(|site| desert_has_genesis(state, site))
    else {
        after.settle_depth::<TRACE, R>(state, registry, trace);
        return;
    };
    let rule = site_genesis(site.card)
        .or_else(|| temporary_genesis_affinity(site.card).map(|_| Rule::Bloom))
        .expect("checked desert Genesis");
    record::<TRACE>(source_card, controller, trace);
    let mut driver = Driver::from_ids(state.frame_ids);
    let root = driver.push(None, ()).expect("new site Genesis root");
    let flow = SiteGenesis {
        controller,
        remaining: smallvec::smallvec![Trigger {
            source: site.into(),
            rule,
        }],
        declared: SmallVec::new(),
        announcing: None,
        driver,
        root,
        entry: None,
        token: None,
        after_movement: Some(Box::new(after)),
    };
    flow.checkpoint(state);
    let _ = Box::new(flow).advance::<TRACE, R>(state, registry, trace);
}

impl SiteGenesis {
    pub(crate) fn defer_entry(&mut self, batch: EntryBatch, arrival: impl Into<Option<Arrival>>) {
        self.entry = Some(EntryContinuation { batch, arrival: arrival.into() });
    }

    pub(crate) fn chooser(&self) -> Option<PlayerId> {
        self.driver
            .decision()
            .map(|decision| decision.player().into())
    }

    pub(crate) fn actions(&self, player: PlayerId, out: &mut Vec<Action>) {
        if let (Ok(player), Some(decision)) = (player.try_into(), self.driver.decision()) {
            out.extend_from_slice(decision.offers(player));
        }
    }

    pub(crate) fn respond(
        state: &mut GameState,
        player: PlayerId,
        action: Action,
    ) -> Result<(), &'static str> {
        if let Action::ChooseSiteGenesisTarget { source_sq, target_sq } = action
            && let Some(trigger) = state.site_genesis.as_ref().and_then(|flow| flow.announcing)
            && matches!(trigger.rule, Rule::GrantAtopNearbyTargetUntilNextTurn { .. })
        {
            let source = trigger.source.find(state).ok_or("missing site Genesis source")?;
            if source.sq != source_sq || !source_active(state, &source)
                || !matches!(state.sites.get(usize::from(target_sq)), Some(Some(_)))
                || nearby_mask(source.sq, state.edges_connected()) & bit(target_sq) == 0
            {
                return Err("illegal nearby site");
            }
        }
        if let Action::ChooseSiteGenesisTarget {
            source_sq,
            target_sq,
        } = action
            && let Some(trigger) = state.site_genesis.as_ref().and_then(|flow| flow.announcing)
            && let Rule::SwapSites {diagonal,..} = trigger.rule
        {
            let source = trigger
                .source
                .find(state)
                .ok_or("Atlas Wanderers source site is gone")?;
            if source.sq != source_sq
                || usize::from(target_sq) >= state.sites.len()
                || crate::movement::site::exchange_destinations(state, &source, diagonal) & bit(target_sq) == 0
            {
                return Err("illegal Atlas Wanderers site choice");
            }
        }
        if let Action::ChooseSiteGenesisToken { source_sq, region: Some(region) } = action {
            let flow = state.site_genesis.as_ref().expect("site Genesis decision");
            let choice = flow.token.ok_or("no Genesis token choice pending")?;
            if !choice.places(state, player).any(|at| at.sq == source_sq && at.region == region) {
                return Err("illegal site Genesis token placement");
            }
        }
        let flow = state.site_genesis.as_mut().expect("site Genesis decision");
        let decision = flow
            .driver
            .decision()
            .ok_or("site Genesis is still resolving")?;
        flow.driver
            .respond(
                decision.id(),
                player.try_into().map_err(|_| "invalid Genesis player")?,
                &action,
            )
            .map_err(|_| "illegal site Genesis choice")?;
        match action {
            Action::OrderSiteGenesis { sq } => {
                let index = flow
                    .remaining
                    .iter()
                    .position(|trigger| trigger.source.sq == sq)
                    .expect("offered Genesis source");
                flow.announcing = Some(flow.remaining.remove(index));
            }
            Action::ChooseSiteGenesisTarget { target_sq, .. } => {
                let target = state.realm.sites[usize::from(target_sq)].map(Occurrence::from);
                let trigger = flow
                    .announcing
                    .take()
                    .expect("declaring a targeted Genesis");
                flow.declared.push(Declared { trigger, target });
            }
            Action::ChooseSiteGenesisToken { region, .. } => {
                let choice = flow.token.take().expect("offered Genesis token");
                flow.token = region.map(|region| TokenChoice { region: Some(region), ..choice });
            }
            _ => unreachable!("accepted site Genesis action"),
        }
        Ok(())
    }

    fn checkpoint(&self, state: &mut GameState) {
        state.frame_ids.merge(self.driver.ids());
    }

    fn ask(&mut self, state: &mut GameState, choices: SmallVec<[Action; 4]>) {
        self.driver.sync_ids(state.frame_ids);
        self.driver
            .ask_choices(
                self.root,
                self.controller
                    .try_into()
                    .expect("valid Genesis controller"),
                choices,
            )
            .expect("ready Genesis frame");
        self.checkpoint(state);
    }

    /// Returns whether the batch has finished and the site play may continue.
    pub(crate) fn advance<const TRACE: bool, R: ScriptRegistry>(
        mut self: Box<Self>,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> bool {
        if self.chooser().is_some() {
            state.site_genesis = Some(self);
            return false;
        }
        if let Some(choice) = self.token.take() {
            if let Some(id) = choice.place(state, self.controller) {
                let mut batch = EntryBatch::default();
                batch.push(id);
                batch.after_site_genesis(self).resume::<TRACE, R>(state, registry, trace);
                return false;
            }
            check_state_based_with::<TRACE, R>(state, registry, trace);
            if state.death_flow.is_some() {
                self.wait_for_deaths(state);
                return false;
            }
        }
        while !self.remaining.is_empty() || self.announcing.is_some() {
            let trigger = if let Some(trigger) = self.announcing.take() {
                trigger
            } else if self.remaining.len() == 1 {
                self.remaining.remove(0)
            } else {
                let choices = self
                    .remaining
                    .iter()
                    .map(|trigger| Action::OrderSiteGenesis {
                        sq: trigger.source.sq,
                    })
                    .collect();
                self.ask(state, choices);
                state.site_genesis = Some(self);
                return false;
            };

            if let Some(site) = trigger.source.find(state) {
                let area = match trigger.rule {
                    Rule::Scorch | Rule::GrantAtopNearbyTargetUntilNextTurn { .. } => {
                        let area = nearby_mask(site.sq, state.edges_connected());
                        state
                            .sites
                            .iter()
                            .flatten()
                            .fold(0, |mask, target| mask | bit(target.sq))
                            & area
                    }
                    Rule::SwapSites { diagonal, .. } => crate::movement::site::exchange_destinations(state, &site, diagonal),
                    Rule::BreakWards | Rule::ProtectNearby | Rule::NextCast(_) | Rule::PaidToken(_) | Rule::Bloom | Rule::AirSpellcaster { .. } => 0,
                };
                if area != 0 {
                    let choices = crate::ecs::geometry::squares(area)
                        .map(|target_sq| Action::ChooseSiteGenesisTarget {
                            source_sq: site.sq,
                            target_sq,
                        })
                        .collect();
                    self.announcing = Some(trigger);
                    self.ask(state, choices);
                    state.site_genesis = Some(self);
                    return false;
                }
            }
            self.declared.push(Declared {
                trigger,
                target: None,
            });
        }

        while !self.declared.is_empty() && state.phase != Phase::Over {
            let declared = self.declared.remove(0);
            match resolve::<TRACE>(state, self.controller, declared, self.entry.as_mut(), trace) {
                Resolution::Skipped => continue,
                Resolution::Applied => check_state_based_with::<TRACE, R>(state, registry, trace),
                Resolution::OfferToken(choice) => {
                    let mut offers: SmallVec<[Action; 4]> = choice.places(state, self.controller)
                        .map(|at| Action::ChooseSiteGenesisToken { source_sq: at.sq, region: Some(at.region) })
                        .collect();
                    if !offers.is_empty() {
                        let Action::ChooseSiteGenesisToken { source_sq, .. } = offers[0] else { unreachable!() };
                        offers.push(Action::ChooseSiteGenesisToken { source_sq, region: None });
                        self.token = Some(choice);
                        self.ask(state, offers);
                        state.site_genesis = Some(self);
                        return false;
                    }
                }
                Resolution::Damage(ctx, hits) => {
                    scripted_damage::start_effect::<TRACE, R>(
                        state,
                        ctx,
                        hits.iter().copied(),
                        scripted_damage::Return::SiteGenesis(self),
                        registry,
                        trace,
                    );
                    return false;
                }
            }
            if state.death_flow.is_some() {
                self.wait_for_deaths(state);
                return false;
            }
        }
        self.driver.sync_ids(state.frame_ids);
        self.driver
            .finish(self.root, ())
            .expect("resolved Genesis frame");
        self.checkpoint(state);
        if let Some(entry) = self.entry.take() {
            entry
                .batch
                .after_genesis::<TRACE, R>(entry.arrival, state, registry, trace);
            crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
            return false;
        }
        if let Some(after) = self.after_movement.take() {
            after.settle_depth::<TRACE, R>(state, registry, trace);
            return false;
        }
        true
    }

    fn wait_for_deaths(self: Box<Self>, state: &mut GameState) {
        let root = Some(self.root);
        attach_caller(state, root, Continuation::SiteGenesis(self));
    }

    pub(crate) fn after_damage<const TRACE: bool, R: ScriptRegistry>(
        self: Box<Self>,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        check_state_based_with::<TRACE, R>(state, registry, trace);
        if state.death_flow.is_some() {
            self.wait_for_deaths(state);
        } else {
            state.site_genesis = Some(self);
            crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
        }
    }
}

fn source_active(state: &GameState, site: &Site) -> bool {
    !state.site_is_silenced(site.sq) && !state.acid_rain_at(site.sq)
}

fn record<const TRACE: bool>(card: CardId, controller: PlayerId, trace: &mut Vec<TraceHit>) {
    if TRACE {
        trace.push(TraceHit {
            card,
            controller,
            hook_kind: HookKind::Genesis,
        });
    }
}

fn resolve<const TRACE: bool>(
    state: &mut GameState,
    controller: PlayerId,
    declared: Declared,
    entry: Option<&mut EntryContinuation>,
    trace: &mut Vec<TraceHit>,
) -> Resolution {
    let Some(site) = declared
        .trigger
        .source
        .find(state)
        .filter(|site| matches!(declared.trigger.rule, Rule::SwapSites { .. }) || source_active(state, site))
    else {
        return Resolution::Skipped;
    };
    match declared.trigger.rule {
        Rule::Scorch | Rule::GrantAtopNearbyTargetUntilNextTurn { .. } => {
            let area = nearby_mask(site.sq, state.edges_connected());
            let Some(target) = declared
                .target
                .and_then(|target| target.find(state))
                .filter(|target| area & bit(target.sq) != 0)
            else {
                return Resolution::Skipped;
            };
            record::<TRACE>(site.card, controller, trace);
            if target.ward && target.controller != controller {
                state.sites[usize::from(target.sq)].as_mut().expect("bound site").ward = false;
                return Resolution::Applied;
            }
            if let Rule::GrantAtopNearbyTargetUntilNextTurn { keywords } = declared.trigger.rule {
                state.site_modifiers.grant_atop(site, controller, target.into(), keywords);
                return Resolution::Applied;
            }
            let at = Loc {
                sq: target.sq,
                region: Region::Surface,
            };
            let mut hits = StackVec::<(u16, i16), UNIT_CAPACITY>::new();
            for unit in &state.units {
                if !unit.is_avatar && crate::ecs::geometry::occupies(state, unit, at) {
                    hits.push((unit.id, 1));
                }
            }
            let ctx = EffectCtx {
                source_card: site.card,
                source_unit: None,
                controller,
                sq: site.sq,
                region: Region::Surface,
                target_unit: None,
                target_sq: Some(target.sq),
            };
            return Resolution::Damage(ctx, hits);
        }
        Rule::BreakWards => {
            record::<TRACE>(site.card, controller, trace);
            let area = nearby_mask(site.sq, state.edges_connected());
            let near = geometry::near_site(state, site.sq);
            let broken: SmallVec<[usize; 8]> = (0..state.units.len())
                .filter(|&slot| geometry::locations(state, &state.units[slot]).any(near))
                .collect();
            for slot in broken {
                state.units[slot].ward = false;
            }
            for site in state.sites.iter_mut().flatten() {
                if area & bit(site.sq) != 0 {
                    site.ward = false;
                }
            }
        }
        Rule::Bloom => {
            let affinity = temporary_genesis_affinity(site.card).expect("site affinity ability");
            record::<TRACE>(site.card, controller, trace);
            state.sites[usize::from(site.sq)]
                .as_mut()
                .unwrap()
                .temporary_affinity
                .add(affinity);
        }
        Rule::PaidToken(kind) => {
            record::<TRACE>(site.card, controller, trace);
            return Resolution::OfferToken(TokenChoice { source: site.into(), kind, region: None });
        }
        Rule::NextCast(filter) => {
            record::<TRACE>(site.card, controller, trace);
            crate::casting::destination_grant::Grant::site(state, site.into(), filter);
        }
        Rule::ProtectNearby => {
            record::<TRACE>(site.card, controller, trace);
            state.nearby_protection.push(NearbyProtection {
                source: site.into(),
                controller,
            });
        }
        Rule::AirSpellcaster { air, discount } => {
            if state.thresholds_of(controller).air >= air {
                record::<TRACE>(site.card, controller, trace);
                crate::casting::site_spellcaster::grant_turn_spellcaster(state, site, discount);
            }
        }
        Rule::SwapSites { diagonal, card } => {
            let Some(target) = declared
                .target
                .and_then(|target| target.find(state))
                .filter(|target| {
                    crate::movement::site::exchange_destinations(state, &site, diagonal) & bit(target.sq) != 0
                })
            else {
                return Resolution::Skipped;
            };
            record::<TRACE>(card, controller, trace);
            crate::movement::site::swap_sites::<TRACE>(state, site, target, controller, trace);
            if let Some(arrival) = entry.and_then(|entry| entry.arrival.as_mut())
                && let Some(slot) = state.unit_index(arrival.id)
                && state.units[slot].sq == target.sq
            {
                // Entry still belongs to the original site, which now occupies the other square.
                arrival.loc.sq = target.sq;
            }
        }
    }
    Resolution::Applied
}
