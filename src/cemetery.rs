use crate::engine::Placement;
use crate::access_fee::Fee;
use crate::game::ActionError;
use crate::cards::{CardId, CardType};
use crate::generated_rule_permissions::Resurrection::*;
use crate::collection::access_cost;
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, CemeteryCard};
use crate::grid::{Loc, Region, bit};
use crate::casting::minion::{REGIONS, effect_locations};
use crate::state::{GameState, PlayerId};
use crate::summon::{EffectEntries, EffectEntry, EntrySource};

/// Resolve replacement effects from the current field. Batch callers may
/// reuse the result while only a player's card piles are changing.
#[derive(Clone, Copy)]
pub(crate) enum Destination {
    Cemetery,
    Banished,
}

impl Destination {
    pub(crate) fn reserve(self, seat: &mut crate::state::PlayerState, count: usize) -> Result<(), ()> {
        match self {
            Self::Cemetery => seat.cemetery.try_reserve(count).map_err(|_| ()),
            Self::Banished => seat.banished.try_reserve(count).map_err(|_| ()),
        }
    }

    /// Only a card actually placed in the cemetery can grant a permission
    /// tied to a cemetery occurrence.
    pub(crate) fn place(self, seat: &mut crate::state::PlayerState, card: CardId) -> Option<usize> {
        match self {
            Self::Cemetery => {
                let index = seat.cemetery.len();
                seat.cemetery.push(card);
                Some(index)
            }
            Self::Banished => {
                seat.banished.push(card);
                None
            }
        }
    }
}

impl crate::state::PlayerState {
    /// Plunder permissions and recent deaths are both in physical slot order.
    /// Compact those sparse indexes alongside the cards, including equal copies.
    pub(crate) fn banish_cemetery_where(&mut self, _: Fee, mut select: impl FnMut(CardId) -> bool) -> usize {
        let mut marks = [
            (self.plundered_cemetery.as_mut_slice(), 0, 0),
            (self.died_this_turn.as_mut_slice(), 0, 0),
        ];
        let (mut read, mut kept) = (0, 0);
        self.cemetery.retain(|&mut card| {
            let banish = select(card);
            for (slots, next, out) in &mut marks {
                if slots.get(*next) == Some(&read) {
                    if !banish {
                        slots[*out] = kept;
                        *out += 1;
                    }
                    *next += 1;
                }
            }
            read += 1;
            if banish {
                self.banished.push(card);
            } else {
                kept += 1;
            }
            !banish
        });
        let [(_, _, permissions), (_, _, deaths)] = marks;
        self.plundered_cemetery.truncate(permissions);
        self.died_this_turn.truncate(deaths);
        read - kept
    }
}

/// The entire effect pays once, independently of the number of cards it moves.
/// Effects with other destinations continue when access is declined or unaffordable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access {
    Free,
    Offer(u8),
    Unavailable,
}

impl GameState {
    pub(crate) fn cemetery_access(&self, player: PlayerId) -> Access {
        match access_cost(self) {
            0 => Access::Free,
            cost if self.available_mana(player) >= u16::from(cost) => Access::Offer(cost),
            _ => Access::Unavailable,
        }
    }

    /// Read "your cemetery" in rule text. Incoming cards still go to their physical owner.
    pub(crate) fn controlled_cemetery(&self, player: PlayerId) -> &[CardId] {
        &self.players[usize::from(self.effective_cemetery_owner(player))].cemetery
    }

    /// Physical piles a player may take cards from, controlled pile first.
    /// A rule restricted to "your cemetery" never traverses the other pile.
    pub(crate) fn accessible_cemeteries(
        &self, actor: PlayerId, either: bool,
    ) -> impl Iterator<Item = (PlayerId, &[CardId])> {
        let own = self.effective_cemetery_owner(actor);
        let other = 1 - own;
        let allowed = either && !crate::catalog::site_triggers::cemetery_protected_from_opponent(self, other, actor);
        std::iter::once(own)
            .chain(allowed.then_some(other))
            .map(|owner| (owner, self.players[usize::from(owner)].cemetery.as_slice()))
    }

    pub(crate) fn banish_accessible_cemetery_cards(
        &mut self,
        actor: PlayerId,
        fee: Fee,
        select: impl Fn(CardId) -> bool,
    ) -> usize {
        let mut total = 0;
        for owner in [0, 1] {
            if !crate::catalog::site_triggers::cemetery_protected_from_opponent(self, owner, actor) {
                total += self.players[usize::from(owner)].banish_cemetery_where(fee, &select);
            }
        }
        total
    }

    /// Everything destroyed together goes where it would have gone before any of it left,
    /// so Kor Crematory banishes itself and what is destroyed with it.
    pub(crate) fn begin_destruction(&mut self) {
        self.cremating |= crate::catalog::site_triggers::banish_instead_of_cemetery(self);
    }

    pub(crate) fn cemetery_destination(&self) -> Destination {
        if self.cremating { Destination::Banished } else { self.current_destination() }
    }

    fn current_destination(&self) -> Destination {
        if crate::catalog::site_triggers::banish_instead_of_cemetery(self) {
            Destination::Banished
        } else {
            Destination::Cemetery
        }
    }

    pub(crate) fn reserve_cemetery(&mut self, owner: PlayerId, count: usize) -> Result<(), ()> {
        self.cemetery_destination().reserve(&mut self.players[usize::from(owner)], count)
    }

    /// Magic and activation sacrifices enter the cemetery after resolution.
    /// A Crematory destroyed by the effect no longer applies at that point.
    pub(crate) fn put_resolved_card(&mut self, owner: PlayerId, card: CardId) {
        self.current_destination().place(&mut self.players[usize::from(owner)], card);
    }

    /// Cemetery control affects access. Incoming cards still go to their
    /// physical owner's pile, including while the two cemeteries are swapped.
    pub(crate) fn put_in_cemetery(&mut self, owner: PlayerId, card: CardId) {
        // A sacrificed Rubble leaves no card behind.
        if card == crate::generated_rule_permissions::RUBBLE_SITE {
            return;
        }
        self.cemetery_destination().place(&mut self.players[usize::from(owner)], card);
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub(crate) enum CemeteryPrompt {
    Access {
        ctx: EffectCtx,
        cost: u8,
    },
    Raise {
        ctx: EffectCtx,
        owner: PlayerId,
        index: usize,
    },
    Boneyard {
        ctx: EffectCtx,
        player: PlayerId,
        first: Option<(usize, Region)>,
    },
    BoneRabble {
        player: PlayerId,
        sq: u8,
        remaining: u8,
    },
}

impl CemeteryPrompt {
    pub(crate) fn placement_square(self) -> Option<u8> {
        match self {
            Self::Boneyard { ctx, .. } => Some(ctx.sq),
            Self::BoneRabble { sq, .. } => Some(sq),
            _ => None,
        }
    }
}

fn cemetery_choice(placement: Option<Placement>) -> Result<Option<(usize, Region)>, &'static str> {
    match placement {
        Some(Placement::Cemetery { index, region }) => Ok(Some((index, region))),
        None => Ok(None),
        _ => Err("choose a cemetery card and region or decline"),
    }
}

impl AccessPayload for CemeteryPrompt {
    fn source(self, _: &GameState) -> Option<CardId> {
        match self {
            Self::Access { ctx, .. } | Self::Raise { ctx, .. } | Self::Boneyard { ctx, .. } => Some(ctx.source_card),
            Self::BoneRabble { .. } => None,
        }
    }

    fn player(self) -> PlayerId {
        match self {
            Self::Access { ctx, .. } => ctx.controller,
            Self::Raise { ctx, .. } => ctx.controller,
            Self::Boneyard { player, .. } => player,
            Self::BoneRabble { player, .. } => player,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if self.player() != player {
            return;
        }
        match self {
            Self::Access { cost, .. } => {
                if state.available_mana(player) >= u16::from(cost) {
                    offer(Action::ChoosePayment { pay: true });
                }
                offer(Action::ChoosePayment { pay: false });
            }
            Self::Raise { owner, index, .. } => {
                let Some(&card) = state.players[owner as usize].cemetery.get(index) else {
                    return;
                };
                for (region, mut squares) in REGIONS.into_iter().zip(effect_locations(
                    state,
                    player,
                    card,
                    &state.terrain_masks(),
                )) {
                    while squares != 0 {
                        let sq = squares.trailing_zeros() as u8;
                        squares &= squares - 1;
                        offer(Action::RaiseMinion {
                            dest: Loc { sq, region },
                        });
                    }
                }
            }
            Self::Boneyard { ctx, .. } => {
                choices(state, player, ctx.sq, |index, region| {
                    offer(Action::ChoosePlacement {
                        placement: Some(Placement::Cemetery { index, region }),
                    });
                });
                offer(Action::ChoosePlacement { placement: None });
            }
            Self::BoneRabble { sq,.. } => {
                if state.next_id != 0 {
                    for (index, &card) in state.controlled_cemetery(player).iter().enumerate()
                    {
                        if returns_here(state,card,sq) {
                            offer(Action::ChoosePlacement {
                                placement: Some(Placement::Cemetery { index, region: Region::Surface }),
                            });
                        }
                    }
                }
                offer(Action::ChoosePlacement { placement: None });
            }
        }
    }
}

fn returns_here(state:&GameState,card:CardId,sq:u8)->bool {
    let Some(MayReturnHereOnSitePlay {element})=card.resurrection() else {return false};
    state.sites.get(usize::from(sq)).and_then(Option::as_ref).is_some_and(|site| !site.is_rubble && site.card.def().elements.0 & element !=0)
}
pub(crate) fn on_site_played(state: &mut GameState, player: PlayerId, site: crate::state::Site) {
    if site.is_rubble
        || site.controller != player
        || state.cemetery_prompt.is_some()
        || state.next_id == 0
        || !state.can_pay_access(player, 0)
    {
        return;
    }
    let sq = site.sq;
    let count = state.controlled_cemetery(player)
        .iter()
        .filter(|&&c| returns_here(state,c,sq))
        .count();
    if count > 0 {
        open(
            state,
            CemeteryPrompt::BoneRabble {
                player,
                sq: site.sq,
                remaining: count.min(usize::from(u8::MAX)) as u8,
            },
        );
    }
}

pub(crate) fn start<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let hook = match ctx.source_card.resurrection() {
        Some(EachMaySummonHere {..})=>HookKind::Genesis,
        Some(RandomDeadMinion {..})=>HookKind::Cast,
        _=>return false,
    };
    if TRACE {
        trace.push(TraceHit {
            card: ctx.source_card,
            controller: ctx.controller,
            hook_kind: hook,
        });
    }
    if state.next_id == 0 {
        return true;
    }
    // A mutual offer allows the second player to access their own cards
    // even if the initiating player cannot affect them.
    if dead_minions(state, ctx.controller).next().is_none()
        && (!matches!(ctx.source_card.resurrection(), Some(EachMaySummonHere { .. }))
            || dead_minions(state, 1 - ctx.controller).next().is_none())
    {
        return true;
    }
    begin_access::<TRACE, R>(state, *ctx, registry, trace);
    true
}

/// Every site Genesis and immediate spell that must take cards from a collection or
/// cemetery starts here. It does nothing more once access is declined or out of reach.
pub(crate) fn begin_access<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: EffectCtx, registry: &R, trace: &mut Vec<TraceHit>,
) {
    match state.cemetery_access(ctx.controller) {
        Access::Free => resolve_access::<TRACE, R>(state, ctx, registry, trace),
        Access::Offer(cost) => open(state, CemeteryPrompt::Access { ctx, cost }),
        Access::Unavailable => {}
    }
}

fn resolve_access<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: EffectCtx, registry: &R, trace: &mut Vec<TraceHit>,
) {
    if ctx.source_card.resurrection().is_some() {
        prepare(state, ctx);
    } else if ctx.source_card.def().card_type == CardType::Site {
        crate::catalog::sites_auras::banish_dead(state, &ctx);
    } else {
        crate::catalog::targeted_magic::take_cards::<TRACE, R>(state, ctx, registry, trace);
    }
}

/// Every physical card the actor may affect, in public pile order.
/// Test access once per cemetery before enumerating its cards.
pub(crate) fn accessible_cards(
    state: &GameState,
    actor: PlayerId,
) -> impl Iterator<Item = (CemeteryCard, CardId)> + '_ {
    state.players.iter().enumerate()
        .filter(move |(owner, _)| {
            !crate::catalog::site_triggers::cemetery_protected_from_opponent(state, *owner as PlayerId, actor)
        })
        .flat_map(|(owner, player)| {
            player.cemetery.iter().copied().enumerate().map(move |(index, card)| {
                (CemeteryCard { owner: owner as PlayerId, index }, card)
            })
        })
}

/// This ordering also defines random outcomes and their viewer projection.
pub(crate) fn dead_minions(
    state: &GameState,
    actor: PlayerId,
) -> impl Iterator<Item = (CemeteryCard, CardId)> + '_ {
    accessible_cards(state, actor).filter(|(_, card)| card.def().cast_type() == CardType::Minion)
}

fn order(state:&GameState,card:CardId)->[PlayerId;2] {
    let active=state.active_player;
    if matches!(card.resurrection(),Some(EachMaySummonHere {nonactive_first:true})) {
        [1-active,active]
    }else{[active,1-active]}
}

fn prepare(state: &mut GameState, ctx: EffectCtx) {
    if matches!(ctx.source_card.resurrection(),Some(EachMaySummonHere {..})) {
        let [player,last]=order(state,ctx.source_card);
        if has_boneyard_choice(state, player, ctx.sq) {
            open(
                state,
                CemeteryPrompt::Boneyard {
                    ctx,
                    player,
                    first: None,
                },
            );
        } else if has_boneyard_choice(state, last, ctx.sq) {
            open(
                state,
                CemeteryPrompt::Boneyard {
                    ctx,
                    player: last,
                    first: None,
                },
            );
        }
    } else {
        let candidates: Vec<_> = (0..dead_minions(state, ctx.controller).count() as u16).collect();
        if let Some(outcome) = crate::random::determine(
            state,
            ctx.controller,
            &candidates,
            crate::random::Continuation::Raise(ctx),
        ) {
            pick_raise_candidate(state, ctx, outcome);
        }
    }
}

pub(crate) fn pick_raise_candidate(state: &mut GameState, ctx: EffectCtx, outcome: u16) {
    let (CemeteryCard { owner, index }, card) = dead_minions(state, ctx.controller)
        .nth(outcome as usize)
        .expect("sampled dead minion");
    if effect_locations(state, ctx.controller, card, &state.terrain_masks()) == [0; 4] {
        if matches!(ctx.source_card.resurrection(),Some(RandomDeadMinion {banish_if_no_location:true})) {banish_from_cemetery(state, owner,index);}
    } else {
        open(state, CemeteryPrompt::Raise { ctx, owner, index });
    }
}

fn choices(state: &GameState, player: PlayerId, sq: u8, mut offer: impl FnMut(usize, Region)) {
    let terrain = state.terrain_masks();
    let grave = state.controlled_cemetery(player);
    for (index, &card) in grave.iter().enumerate() {
        if card.def().cast_type() != CardType::Minion || grave[..index].contains(&card) {
            continue;
        }
        for (region, squares) in REGIONS
            .into_iter()
            .zip(effect_locations(state, player, card, &terrain))
        {
            if squares & bit(sq) != 0 {
                offer(index, region);
            }
        }
    }
}

fn has_boneyard_choice(state: &GameState, player: PlayerId, sq: u8) -> bool {
    let mut has_choice = false;
    choices(state, player, sq, |_, _| has_choice = true);
    has_choice
}

fn banish_from_cemetery(state: &mut GameState, owner: PlayerId, index: usize) {
    let player = &mut state.players[owner as usize];
    let card = player.remove_cemetery_card(index, Fee::PAID);
    player.banished.push(card);
}

/// A return selected by index in the controller's current cemetery.
pub(crate) fn controlled_entry(
    state: &GameState, player: PlayerId, index: usize, dest: Loc, fee: Fee,
) -> EffectEntry {
    entry(state, state.effective_cemetery_owner(player), index, player, dest, fee)
}

pub(crate) fn entry(
    state: &GameState,
    owner: PlayerId,
    index: usize,
    controller: PlayerId,
    dest: Loc,
    _: Fee,
) -> EffectEntry {
    EffectEntry::new(
        state, crate::summon::Origin::Cemetery(index),
        state.players[usize::from(owner)].cemetery[index], owner, controller, dest,
    )
}

fn open(state: &mut GameState, prompt: CemeteryPrompt) {
    state.cemetery_prompt = Some(AccessPrompt::new(state, prompt));
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), ActionError> {
    let pending = state
        .cemetery_prompt
        .as_ref()
        .expect("pending cemetery choice");
    let prompt = pending.payload();
    if player != pending.player() {
        return Err(ActionError::InvalidChoice("waiting for the other player"));
    }
    match (prompt, action) {
        (CemeteryPrompt::Access { ctx, cost }, Action::ChoosePayment { pay }) => {
            if pay && state.available_mana(player) < u16::from(cost) {
                return Err(ActionError::InsufficientResources("not enough mana for cemetery access"));
            }
            AccessPrompt::complete(
                &mut state.cemetery_prompt,
                player,
                action,
                "expected a cemetery choice",
            )?;
            if pay {
                state.record_mana_spent(player, u16::from(cost));
                resolve_access::<TRACE, R>(state, ctx, registry, trace);
            }
        }
        (CemeteryPrompt::Raise { ctx, owner, index }, Action::RaiseMinion { dest }) => {
            let card = *state.players[owner as usize]
                .cemetery
                .get(index)
                .ok_or(ActionError::InvalidChoice("illegal destination for Raise Dead"))?;
            if dest.sq as usize >= state.sites.len()
                || effect_locations(state, player, card, &state.terrain_masks())
                    [dest.region as usize]
                    & bit(dest.sq)
                    == 0
            {
                return Err(ActionError::InvalidChoice("illegal destination for Raise Dead"));
            }
            AccessPrompt::complete(
                &mut state.cemetery_prompt,
                player,
                action,
                "illegal destination for Raise Dead",
            )?;
            EffectEntries::new(EntrySource::Effect(ctx), [entry(state, owner, index, player, dest, Fee::PAID)])
                .resume::<TRACE, R>(state, registry, trace);
        }
        (CemeteryPrompt::Boneyard { ctx, first, .. }, Action::ChoosePlacement { placement }) => {
            let choice = cemetery_choice(placement)?;
            if let Some(choice) = choice {
                let mut valid = false;
                choices(state, player, ctx.sq, |index, region| {
                    valid |= (index, region) == choice
                });
                if !valid {
                    return Err(ActionError::InvalidChoice("illegal Boneyard choice"));
                }
            }
            AccessPrompt::complete(
                &mut state.cemetery_prompt,
                player,
                action,
                "illegal Boneyard choice",
            )?;
            let [other,active]=order(state,ctx.source_card);
            if player == other && has_boneyard_choice(state, active, ctx.sq) {
                open(
                    state,
                    CemeteryPrompt::Boneyard {
                        ctx,
                        player: active,
                        first: choice,
                    },
                );
                return Ok(());
            }
            let selected = if player == other {
                [choice, None]
            } else {
                [first, choice]
            };
            let entries = [other, active].into_iter().zip(selected).filter_map(|(controller, selection)| {
                let (index, region) = selection?;
                Some(controlled_entry(state, controller, index, Loc { sq: ctx.sq, region }, Fee::PAID))
            });
            // Boneyard's summons can pause for Genesis. The last entry finishes the spell.
            let summons = EffectEntries::new(EntrySource::Effect(ctx), entries);
            summons
                .finishing(crate::sites::play::OverflowSpell::take_after_site(state))
                .resume::<TRACE, R>(state, registry, trace);
        }
        (
            CemeteryPrompt::BoneRabble {
                sq,
                remaining,
                ..
            },
            Action::ChoosePlacement { placement },
        ) => {
            let selected = match cemetery_choice(placement)? {
                Some((index, region)) => {
                    if region != Region::Surface || state.next_id == 0 {
                        return Err(ActionError::InvalidChoice("illegal Bone Rabble choice"));
                    }
                    let card = *state.controlled_cemetery(player)
                        .get(index)
                        .filter(|&&c| returns_here(state,c,sq))
                        .ok_or(ActionError::InvalidChoice("illegal Bone Rabble choice"))?;
                    Some((index, region, card))
                }
                None => None,
            };
            AccessPrompt::complete(
                &mut state.cemetery_prompt,
                player,
                action,
                "illegal Bone Rabble choice",
            )?;
            let site=state.sites[usize::from(sq)];
            if let Some((index, region, chosen_card)) = selected
                && let Some(fee) = state.pay_access(player)
            {
                let ctx = EffectCtx {
                    source_card: chosen_card,
                    source_unit: None,
                    controller: player,
                    sq,
                    region,
                    target_unit: None,
                    target_sq: None,
                };
                if TRACE {
                    trace.push(TraceHit {
                        card: chosen_card,
                        controller: player,
                        hook_kind: HookKind::CemeterySummon,
                    });
                }
                EffectEntries::new(
                    EntrySource::Effect(ctx),
                    [controlled_entry(state, player, index, Loc { sq, region }, fee)],
                )
                .resume::<TRACE, R>(state, registry, trace);
            }
            if remaining > 1
                && let Some(site) = site
            {
                SiteSummons {
                    player,
                    site: site.into(),
                    remaining: remaining - 1,
                }
                .resume(state);
            }
        }
        _ => return Err(ActionError::InvalidChoice("expected a cemetery choice")),
    }
    Ok(())
}

/// Remaining site-play offers are generated from the cemetery after entry settles.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct SiteSummons {
    player: PlayerId,
    site: crate::ecs::site_genesis::Occurrence,
    remaining: u8,
}

impl SiteSummons {
    pub(crate) fn resume(self, state: &mut GameState) {
        if state.phase == crate::state::Phase::Over || state.cemetery_prompt.is_some() {
            return;
        }
        // A suspended arrival owns its reply. Opening a higher-priority prompt
        // now would invalidate the decision already offered by its frame.
        if let Some(flow) = &mut state.death_flow {
            flow.site_summons = Some(self);
            return;
        }
        let Self { player,site,remaining }=self;
        let Some(sq)=site.find(state).map(|s|s.sq) else {return};
        if state.next_id != 0 && state.can_pay_access(player, 0) && state.controlled_cemetery(player)
            .iter().any(|&c| returns_here(state,c,sq))
        {
            open(state, CemeteryPrompt::BoneRabble { player, sq, remaining });
        }
    }
}
