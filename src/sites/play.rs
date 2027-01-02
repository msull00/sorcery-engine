use crate::cards::{CardId, CardType, Element};
use crate::generated_rule_permissions::{SitePlacement,SiteArrival,AtlasSpell,SiteStack,AtlasPlay};
use crate::ecs::prompt::PromptFrame;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit, TrapAbility, TrapEffect};
use crate::engine::{Action, PromptReply, Activation, PullApartSource, check_state_based_with, fire_genesis, Placement};
use crate::grid::{
    Loc, Region, adjacent_area, adjacent_mask, bit, nearby_mask,
};
use crate::catalog::rift::RiftShift;
use crate::ecs::interrupt::Window;
use crate::sites::placement::{SitePlay, Spot};
use crate::state::{CardBack, GameState, Phase, PlayerId, PlayerState, Site, Unit};
use crate::storyline::Waiting;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub(crate) enum SiteFollowUp {
    Pathfinder { avatar: u16, sq: u8 },
    Geomancer { avatar: u16, sq: u8, earth:u8 },
    Druid { avatar: u16, player: PlayerId, at: Loc, token:CardId },
    ChooseRubble { avatar: u16 },
    /// Landmass and Overflow: play a drawn site.
    MayPlayFromHand { player: PlayerId, card: CardId },
    /// Frontier Settlers move to the site they played and lose their ability.
    SettlersEntry { unit: u16, sq: u8 },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct OverflowChoice {
    player: PlayerId,
    frame: PromptFrame<(), Action>,
}

impl OverflowChoice {
    pub(crate) fn cast<const TRACE: bool, R: ScriptRegistry>(
        state: &mut GameState,
        ctx: EffectCtx,
        zone: crate::unit_magic::FinalZone,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let Some(AtlasSpell::DrawThenMayPlay { draw, .. }) = ctx.source_card.atlas_spell() else { return };
        let (player, card) = (ctx.controller, ctx.source_card);
        state.finish_later(Waiting::Spell(zone));
        state.finish_later(Waiting::Site(SiteFollowUp::MayPlayFromHand { player, card }));
        TraceHit::record::<TRACE>(trace, card, player, HookKind::Cast);
        crate::resolution::draw::cards::<TRACE>(
            state,
            player,
            crate::engine::DeckChoice::Atlas,
            draw.into(),
            trace,
        );
        finish_site_play::<TRACE, R>(state, registry, trace);
    }

    fn offer(state: &mut GameState, player: PlayerId, card: CardId) {
        let mut choices = Vec::new();
        if let Some(AtlasSpell::DrawThenMayPlay { water, .. }) = card.atlas_spell() {
            overflow_sites(state, player, water, &mut choices);
        }
        if !choices.is_empty() {
            let frame = PromptFrame::open(state, player, (), choices);
            state.overflow_choice = Some(Box::new(Self { player, frame }));
        }
    }
}

/// The spell plays the site, so a tapped Avatar or a Pathfinder doesn't limit where it goes.
fn overflow_sites(state: &GameState, player: PlayerId, want_water: bool, choices: &mut Vec<Action>) {
    choices.extend(SitePlay::anywhere(state, player).hand_plays(state, |card| card.def().is_water_site == want_water)
        .into_iter().map(|(hand_idx, spot)| match spot.action(Some(hand_idx)) {
            Action::AvatarPlaySite { hand_idx, sq } => Action::ChoosePlacement { placement: Some(Placement::Hand { hand_idx, sq }) },
            play => play,
        }));
    if !choices.is_empty() {
        choices.push(Action::ChoosePlacement { placement: None });
    }
}

impl OverflowChoice {
    pub(crate) fn player(&self) -> PlayerId {
        self.player
    }

    pub(crate) fn actions(&self, player: PlayerId, out: &mut Vec<Action>) {
        out.extend_from_slice(self.frame.choices(player));
    }

    pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
        state: &mut GameState,
        PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
    ) -> Result<(), &'static str> {
        let pending = state.overflow_choice.as_mut().expect("pending Overflow");
        if player != pending.player() {
            return Err("waiting for the Overflow caster");
        }
        pending
            .frame
            .accept(player, &action)
            .map_err(|_| "illegal Overflow choice")?;
        // The offer listed every legal placement, so the accepted one needs no second check.
        let play = match action {
            Action::ChoosePlacement { placement: Some(Placement::Hand { hand_idx, sq }) } => {
                Some((hand_idx, Spot::plain(sq)))
            }
            _ => Spot::of(action).and_then(|(hand_idx, spot)| Some((hand_idx?, spot))),
        };
        state.overflow_choice.take().unwrap().frame.finish();
        if let Some((hand_idx, spot)) = play {
            spot.play::<TRACE, R>(state, player, Some(hand_idx), registry, trace);
        } else {
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        finish_site_play::<TRACE, R>(state, registry, trace);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct AffinityChoice {
    pub player: PlayerId,
    site: crate::ecs::site_genesis::Occurrence,
    elements: u8,
}

impl AffinityChoice {
    pub(crate) fn actions(self, player: PlayerId, out: &mut Vec<Action>) {
        if player == self.player {
            out.extend(Element::ALL.into_iter().filter(|e| self.elements & (1 << *e as u8) != 0).map(|element| Action::ChooseSiteAffinity { sq: self.site.sq, element }));
        }
    }

    pub(crate) fn respond(self, state: &mut GameState, player: PlayerId, action: Action) -> Result<(), &'static str> {
        let Action::ChooseSiteAffinity { sq, element } = action else {
            return Err("choose a site affinity");
        };
        if player != self.player || sq != self.site.sq || self.elements & (1 << element as u8) == 0 {
            return Err("illegal site affinity choice");
        }
        if let Some(current) = self.site.find(state)
            && !current.is_rubble
            && let Some(site) = state.sites[usize::from(current.sq)].as_mut()
        {
            site.chosen_affinity = Some(element);
        }
        state.site_affinity_choice = None;
        state.refresh_ongoing_effects();
        Ok(())
    }
}

pub(crate) fn resolve_site_arrival<const TRACE: bool>(state: &mut GameState, ctx: &EffectCtx, trace: &mut Vec<TraceHit>) -> bool {
    match ctx.source_card.site_arrival() {
        Some(SiteArrival::ChoosePermanentAffinity { elements }) => {
            let Some(site) = state.sites[ctx.sq as usize].filter(|site| !site.is_rubble && site.card == ctx.source_card) else { return true };
            state.site_affinity_choice = Some(AffinityChoice { player: ctx.controller, site: site.into(), elements });
        }
        Some(SiteArrival::EnemyLifePerNearbySite { loss }) => {
            let enemy = 1 - ctx.controller;
            let nearby = nearby_mask(ctx.sq, state.edges_connected());
            let count = (state.site_owner_mask(enemy) & nearby).count_ones();
            if !ctx.avatar_is_protected(state, enemy) {
                crate::effects::lose_avatar_life(state, enemy, loss * count as i16);
            }
        }
        None => return false,
    }
    if TRACE {
        trace.push(TraceHit { card: ctx.source_card, controller: ctx.controller, hook_kind: HookKind::Genesis });
    }
    true
}

pub(crate) fn druid_follow_up(state: &mut GameState, avatar: &Unit, player: PlayerId) {
    let first_turn = if player == state.first_player { 1 } else { 2 };
    if let Some(crate::generated_rule_permissions::CompanionRule::SummonThenFlip {first_turn_site_action,..}) = avatar.card.companion_rule() && avatar.is_avatar && !avatar.flipped && state.turn == first_turn {
        state.finish_later(Waiting::Site(SiteFollowUp::Druid {
            token:first_turn_site_action, avatar: avatar.id,
            player,
            at: Loc { sq: avatar.sq, region: avatar.region },
        }));
    }
}

pub(crate) fn mirage_replaces(site: Site, player: PlayerId, site_card: CardId) -> bool {
    site_card.placement() == Some(SitePlacement::ReturnOwned)
        && !site.is_rubble
        && site.owner == player
        && site.controller == player
}

pub(crate) fn requires_void(state: &GameState, site: &Site) -> bool {
    !site.is_rubble
        && site.card.placement() == Some(SitePlacement::VoidAdjacent)
        && !state.site_is_silenced(site.sq)
}

fn neighboring_voids(terrain: &crate::grid::TerrainMasks, sq: u8) -> u32 {
    adjacent_mask(sq, terrain.wrap) & (terrain.void | terrain.void_overlap)
}

/// Filling any of these voids would strand an existing Edge of the World.
fn reserved_voids(state: &GameState) -> u32 {
    let mut terrain = None;
    let mut reserved = 0;
    for site in state.sites.iter().flatten().filter(|site| requires_void(state, site)) {
        let terrain = terrain.get_or_insert_with(|| state.terrain_masks());
        let neighbors = neighboring_voids(terrain, site.sq);
        if neighbors.is_power_of_two() {
            reserved |= neighbors;
        }
    }
    reserved
}

/// Keep the squares where neither this site nor an Edge of the World loses its last void.
pub(crate) fn edge_safe_squares(state: &GameState, card: CardId, mut squares: u32) -> u32 {
    if squares == 0 {
        return 0;
    }
    if card.placement() == Some(SitePlacement::VoidAdjacent) {
        let terrain = state.terrain_masks();
        squares = filter_squares(squares, |sq| neighboring_voids(&terrain, sq as u8) != 0);
    }
    let reserved = reserved_voids(state);
    if card.site_overlap() == Some(crate::generated_rule_permissions::SiteOverlap::AdditionalVoid) {
        // The Void retains a void location when its ability is active.
        squares & !(reserved & state.site_silence_mask())
    } else {
        squares & !reserved
    }
}

pub(crate) fn preserves_void(state: &GameState, card: CardId, sq: u8) -> bool {
    edge_safe_squares(state, card, bit(sq)) != 0
}

/// Edges of the World without a void beside them. Something can still protect them from destruction.
fn stranded_edges(state: &GameState) -> u32 {
    let mut stranded = 0;
    let mut terrain = None;
    for site in state.sites.iter().flatten().filter(|site| requires_void(state, site)) {
        let terrain = terrain.get_or_insert_with(|| state.terrain_masks());
        if neighboring_voids(terrain, site.sq) == 0 {
            stranded |= bit(site.sq);
        }
    }
    stranded
}

/// Whether an Edge of the World is about to destroy itself.
pub(crate) fn loses_an_edge(state: &GameState) -> bool {
    crate::ecs::geometry::squares(stranded_edges(state)).any(|sq| {
        let site = state.sites[usize::from(sq)].expect("stranded site");
        !crate::catalog::minion_combat::protects_from_destruction(state, sq, site.controller)
    })
}

/// A silenced Edge can be surrounded legally. It destroys itself when its ability returns.
pub(crate) fn settle_stranded_edges<const TRACE: bool>(state: &mut GameState, trace: &mut Vec<TraceHit>) {
    for sq in crate::ecs::geometry::squares(stranded_edges(state)) {
        let site = state.sites[usize::from(sq)].expect("stranded site");
        crate::effects::destroy_site::<TRACE>(state, sq, site.controller, trace);
    }
}

/// Whether the Avatar's own ability can play a site from the collection.
fn avatar_plays_collection_site(avatar: &Unit) -> bool {
    !(avatar.tapped || avatar.is_disabled() || avatar.silenced || avatar.card.plays_only_from_atlas() || avatar.card.replaces_avatar_on_cast())
}

/// The player's Ersatz Platz, for any ability that plays a site without restriction.
fn collection_site_squares(state: &GameState, player: PlayerId) -> u32 {
    if state.players[player as usize].collection.is_empty() {
        return 0;
    }
    let mut squares = 0;
    for site in state.sites.iter().flatten() {
        if matches!(site.card.site_stack(),Some(SiteStack::BanishForCollectionSite { .. })) && site.controller == player && !site.is_rubble
            && !site.silenced && !state.site_is_silenced(site.sq)
            && !crate::courts::site_is_disabled(state, site)
        {
            squares |= bit(site.sq);
        }
    }
    if squares != 0 && state.available_mana(player) < u16::from(crate::collection::access_cost(state)) {
        return 0;
    }
    squares
}

fn eligible_collection_site(state:&GameState, sq:u8, card: CardId) -> bool {
    let Some(site) = state.sites[usize::from(sq)] else { return false };
    card.def().card_type == CardType::Site && matches!(site.card.site_stack(),Some(SiteStack::BanishForCollectionSite {rarity}) if rarity.matches(card.def().rarity))
}

pub(crate) fn offer_avatar_collection_sites(state: &GameState, player: PlayerId, avatar: &Unit, out: &mut Vec<Action>) {
    if avatar_plays_collection_site(avatar) { offer_collection_sites(state, player, out); }
}

pub(crate) fn offer_collection_sites(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    let squares = collection_site_squares(state, player);
    if squares == 0 { return; }
    let collection = &state.players[player as usize].collection;
    for (i, &card) in collection.iter().enumerate() {
        if !collection[..i].contains(&card) {
            out.extend(crate::ecs::geometry::squares(squares).filter(|&sq|eligible_collection_site(state,sq,card)).map(|sq| Action::PlayCollectionSite { card, sq }));
        }
    }
}

pub(crate) fn play_collection_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, card: CardId, sq: u8, registry: &R, trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let avatar = *state.avatar_of(player).ok_or("no avatar")?;
    if !state.players[player as usize].collection.contains(&card) {
        return Err("site absent from collection");
    }
    if sq as usize >= state.sites.len() || !eligible_collection_site(state,sq,card)
        || !avatar_plays_collection_site(&avatar) || collection_site_squares(state, player) & bit(sq) == 0
    {
        return Err("illegal collection site play");
    }
    let unit = state.avatar_of_mut(player).expect("validated avatar");
    unit.tapped = true;
    if let Some(earth) = rubble_after_earth(state, &avatar) {
        state.finish_later(Waiting::Site(SiteFollowUp::Geomancer { avatar: avatar.id, sq, earth }));
    }
    druid_follow_up(state, &avatar, player);
    replace_with_collection_site::<TRACE, R>(state, player, card, sq, registry, trace);
    Ok(())
}

/// Play an offered site from the collection in place of Ersatz Platz, which is banished.
pub(crate) fn replace_with_collection_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, card: CardId, sq: u8, registry: &R, trace: &mut Vec<TraceHit>,
) {
    let index = state.players[player as usize].collection.iter().position(|&id| id == card).expect("offered site");
    let cost = crate::collection::access_cost(state);
    state.pay_mana(player, cost);
    if state.format != crate::state::GameFormat::Limited {
        state.players[player as usize].remove_collection_card(index, crate::access_fee::Fee::PAID);
    }
    replace_site::<TRACE, R>(state, Site::played(card, player, sq), registry, trace);
    crate::catalog::equipment_rules::level_artifacts_matching_cost(state, player, card);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AvatarSiteAction {
    pub play_from_hand: bool,
    pub draw_from_atlas: bool,
}

pub(crate) fn can_play_hand_site(avatar: &Unit) -> bool {
    !avatar.tapped && !avatar.is_disabled() && !avatar.silenced
        && avatar.card.avatar_site_action().is_some_and(|a| a.play_from_hand)
}

pub(crate) fn can_draw_site(state: &GameState, player: PlayerId, avatar: &Unit) -> bool {
    !state.players[player as usize].atlas.is_empty() && !state.has_no_atlas(player)
        && !avatar.tapped && !avatar.is_disabled() && !avatar.silenced
        && avatar.card.avatar_site_action().is_some_and(|a| a.draw_from_atlas)
}

/// The squares where an avatar is in the void. Codex, Mandatory Actions: its controller may and must
/// use its ability to play a site there, ignoring normal site adjacency. An avatar that has yet to
/// play its first site stands on the surface of a square with no site, which is also a void. One that
/// is oversized can be partly in the void (FAQ, Cloud City and The Rack).
pub(crate) fn voids_under_avatar(state: &GameState, player: PlayerId) -> u32 {
    let occupied = state.avatar_of(player).map_or(0, crate::ecs::geometry::occupied_squares);
    crate::ecs::geometry::squares(occupied)
        .filter(|&sq| state.sites[usize::from(sq)].is_none())
        .fold(0, |mask, sq| mask | bit(sq))
}

/// Where the avatar's own ability can play a site with no placement rule of its own.
pub(crate) fn avatar_site_mask(state: &GameState, player: PlayerId) -> u32 {
    crate::ecs::geometry::squares(voids_under_avatar(state, player))
        .filter(|&sq| !crate::catalog::site_modifiers::salt_the_earth_blocks_site_play(state, sq))
        .fold(state.legal_site_mask(player), |mask, sq| mask | bit(sq))
}

/// Whether the action is the avatar's ability playing a site to one of these squares.
pub(crate) fn plays_site_at(action: &Action, squares: u32) -> bool {
    match *action {
        Action::AvatarPlaySite { sq, .. }
        | Action::AvatarPlayAtlasSite { sq }
        | Action::PlaySiteCopy { sq, .. }
        | Action::PullApart { source: PullApartSource::Site { .. }, sq, .. } => squares & bit(sq) != 0,
        _ => false,
    }
}

fn site_to_play(state: &GameState, player: PlayerId, hand_idx: Option<usize>) -> Option<CardId> {
    let p = &state.players[player as usize];
    match hand_idx {
        Some(idx) => p.hand.get(idx),
        None => p.atlas.last(),
    }
    .copied()
}

pub(crate) fn is_mirror(card: CardId) -> bool {
    card.placement() == Some(SitePlacement::CopyNearby)
}

pub(crate) fn mirror_copy(mirror: CardId, player: PlayerId, sq: u8, source: Site) -> Site {
    // The visible characteristics include a face-down site's draft-site disguise.
    Site {
        copy_card: Some(mirror),
        foundation: source.foundation.map(|base| crate::state::Foundation {physical:None,..base}),
        ..Site::entering_as(source.card, player, sq)
    }
}

/// The Avatar's own ability plays a site, from this hand slot or from the top of the atlas.
pub(crate) fn play_avatar_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    hand_idx: Option<usize>,
    spot: Spot,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let avatar = *state.avatar_of(player).ok_or("no avatar")?;
    let card = site_to_play(state, player, hand_idx).ok_or("no site to play")?;
    if !SitePlay::of_avatar(state, player, &avatar, hand_idx.is_none()).allows(state, card, spot) {
        return Err("illegal site placement");
    }
    let (site, shift) = spot.enter::<TRACE>(state, player, card, trace);
    commit_site_play::<TRACE, R>(state, &avatar, hand_idx, site, shift, registry, trace);
    Ok(())
}

pub(crate) fn take_site_from_hand(player: &mut PlayerState, index: usize, site: &Site) {
    if site.face_down.is_some() {
        player.remove_hidden_hand_card(
            index,
            |back| back == CardBack::Site,
            |card| crate::generated_cards::trap_disguise(card) == Some(site.card),
        );
    } else {
        player.remove_hand_card(index);
    }
}

pub(crate) fn commit_site_play<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    avatar: &Unit,
    hand_idx: Option<usize>,
    mut site: Site,
    shift: Option<RiftShift>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    // A site can enter under the opponent's control. Its owner pays for the play.
    let player = site.owner;
    let p = &mut state.players[player as usize];
    if let Some(idx) = hand_idx {
        take_site_from_hand(p, idx, &site);
    } else {
        let (card, already_revealed) = p.take_atlas_top().expect("validated top site");
        let reveal_for_play = avatar.card.plays_only_from_atlas();
        if site.face_down.is_some() {
            site.trap_revealed = already_revealed || reveal_for_play;
            if TRACE && reveal_for_play && !already_revealed {
                trace.push(TraceHit { card, controller: player, hook_kind: HookKind::AtlasReveal });
            }
        }
    }
    let unit = state.avatar_of_mut(player).expect("validated avatar");
    unit.tapped = true;
    if hand_idx.is_none() && matches!(avatar.card.atlas_play(),Some(AtlasPlay::TopAdjacentOnly {move_there:true})) {
        state.finish_later(Waiting::Site(SiteFollowUp::Pathfinder {
            avatar: avatar.id,
            sq: site.sq,
        }));
    }
    if hand_idx.is_some() && let Some(earth) = rubble_after_earth(state, avatar) {
        state.finish_later(Waiting::Site(SiteFollowUp::Geomancer {
            earth, avatar: avatar.id,
            sq: site.sq,
        }));
    }
    druid_follow_up(state, avatar, player);
    if let Some(shift) = shift {
        shift.apply::<TRACE>(state, player, trace);
    }
    place_site::<TRACE, R>(state, site, registry, trace);
    finish_site_play::<TRACE, R>(state, registry, trace);
}

pub(crate) fn trap_choices(
    state: &GameState,
    site: &Site,
    ability: TrapAbility,
    offer: &mut dyn FnMut(Action),
) {
    match ability.effect {
        TrapEffect::Choices { choices, .. } => choices(state, site, &mut |target_sq, target_unit| {
            offer(Action::SpringTrap { sq: site.sq, target_sq, target_unit });
        }),
        TrapEffect::Location { choices, .. } => choices(state, site, &mut |target| {
            offer(Action::SpringTrapAt { sq: site.sq, target });
        }),
        TrapEffect::Damage(rule) => rule.choices(state, site, offer),
        TrapEffect::Movement(crate::movement::traps::MovementTrap::FlingAtopUnit{diagonal,..}) => {
            crate::traps::flight::offer(state, site, diagonal, offer);
        }
        TrapEffect::Movement(rule) => rule.choices(state, site, &mut |target_sq, target_unit| {
            offer(Action::SpringTrap { sq: site.sq, target_sq, target_unit });
        }),
        TrapEffect::DistinctDirections => offer(Action::SpringTrap {
            sq: site.sq,
            target_sq: None,
            target_unit: None,
        }),
        TrapEffect::Bouldermaw => {
            let tax = crate::catalog::rolling_boulder::trap_access_cost(state, site);
            let mut offered_roll = false;
            if state.available_mana(site.controller) >= u16::from(ability.mana) + u16::from(tax) {
                crate::catalog::rolling_boulder::trap_offer(state, site, &mut |direction, region| {
                    offer(Action::SpringDirectionalTrap { sq: site.sq, direction, region });
                    offered_roll = true;
                });
            }
            if !offered_roll || tax > 0 {
                offer(Action::SpringTrap { sq: site.sq, target_sq: None, target_unit: None });
            }
        }
    }
}

pub(crate) fn spring_trap<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    sq: u8,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let site = state.sites.get(usize::from(sq)).copied().flatten().ok_or("trap unavailable")?;
    let ability = crate::actions::available_trap(state, player, &site, registry)
        .ok_or("trap unavailable")?;
    let mut valid = false;
    trap_choices(state, &site, ability, &mut |offered| valid |= offered == action);
    if !valid {
        return Err("illegal trap choice");
    }

    state.record_mana_spent(player, trap_cost(state, &site, ability, action));
    let card = crate::traps::disarm_trap(state, sq).expect("available trap is face down");
    resolve_trap(
        state,
        sq,
        card,
        ability.effect,
        PromptReply::<TRACE, R> {
            player,
            action,
            registry,
            trace,
        },
    );
    Ok(())
}

pub(crate) fn trap_cost(state: &GameState, site: &Site, ability: TrapAbility, action: Action) -> u16 {
    let access = if matches!((ability.effect, action), (TrapEffect::Bouldermaw, Action::SpringDirectionalTrap { .. })) {
        crate::catalog::rolling_boulder::trap_access_cost(state, site)
    } else {
        0
    };
    u16::from(ability.mana) + u16::from(access)
}

pub(crate) fn resolve_trap<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    sq: u8,
    card: CardId,
    effect: TrapEffect,
    PromptReply {
        player,
        action,
        registry,
        trace,
    }: PromptReply<'_, TRACE, R>,
) {
    if TRACE {
        trace.push(TraceHit { card, controller: player, hook_kind: HookKind::Activate });
    }
    let mut ctx = EffectCtx {
        source_card: card, source_unit: None, controller: player, sq,
        region: Region::Surface, target_unit: None, target_sq: None,
    };
    match (effect, action) {
        (TrapEffect::Choices { resolve, .. }, Action::SpringTrap { target_sq, target_unit, .. }) => {
            ctx.target_sq = target_sq;
            ctx.target_unit = target_unit;
            resolve(state, &ctx);
        }
        (TrapEffect::Location { resolve, .. }, Action::SpringTrapAt { target, .. }) => {
            resolve(state, &ctx, target);
        }
        (TrapEffect::Damage(rule), action) => {
            rule.resolve::<TRACE, R>(state, ctx, action, registry, trace);
            return;
        }
        (TrapEffect::Movement(rule), Action::SpringTrap { target_sq, target_unit, .. }) => {
            ctx.target_sq = target_sq;
            ctx.target_unit = target_unit;
            rule.resolve::<TRACE, R>(state, &ctx, registry, trace);
            return;
        }
        (
            TrapEffect::Movement(crate::movement::traps::MovementTrap::FlingAtopUnit{..}),
            Action::SpringTrapAlong { target_sq, target_unit, path, .. },
        ) => {
            ctx.target_sq = Some(target_sq);
            ctx.target_unit = Some(target_unit);
            crate::traps::flight::resolve::<TRACE, R>(state, &ctx, Some(path), registry, trace);
            return;
        }
        (TrapEffect::DistinctDirections, Action::SpringTrap { .. }) => {
            crate::combat::projectile::start_distinct_directions::<TRACE, R>(state, ctx, registry, trace);
            return;
        }
        (TrapEffect::Bouldermaw, Action::SpringDirectionalTrap { direction, region, .. }) => {
            ctx.region = region;
            crate::catalog::rolling_boulder::trap_resolve::<TRACE, R>(state, &ctx, direction, registry, trace);
            return;
        }
        (TrapEffect::Bouldermaw, Action::SpringTrap { .. }) => {}
        _ => unreachable!("validated trap choice"),
    }
    check_state_based_with::<TRACE, R>(state, registry, trace);
}

pub(crate) fn reveal_unplayable_top<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    if state.avatar_of(player).is_some_and(|avatar| avatar.id == source_id) {
        let avatar = state.avatar_of(player).ok_or("no avatar")?;
        if !can_reveal_unplayable_top(state, player, avatar) {
            return Err("atlas reveal unavailable");
        }
        let card = state.players[player as usize].reveal_atlas_top();
        if TRACE {
            trace.push(TraceHit { card, controller: player, hook_kind: HookKind::AtlasReveal });
        }
        state.avatar_of_mut(player).unwrap().tapped = true;
        return Ok(());
    }
    crate::catalog::genesis_zones::reveal_unplayable_settlers::<TRACE>(state, player, source_id, trace)
}

fn can_replace_rubble_public(
    state: &GameState,
    player: PlayerId,
    avatar: &Unit,
) -> bool {
    avatar.card.replaces_rubble_from_atlas()
        && !avatar.tapped
        && !avatar.is_disabled()
        && !avatar.silenced
        && !state.players[player as usize].atlas.is_empty()
        && filter_squares(adjacent_area(avatar.sq, state.edges_connected()), |sq| {
            state.sites[sq].is_some_and(|site| site.replaceable_rubble())
        }) != 0
}

fn can_reveal_unplayable_top(
    state: &GameState,
    player: PlayerId,
    avatar: &Unit,
) -> bool {
    let public_ready = (avatar.card.plays_only_from_atlas()
        && !avatar.tapped
        && !avatar.is_disabled()
        && !avatar.silenced
        && !state.players[player as usize].atlas.is_empty())
        || can_replace_rubble_public(state, player, avatar);
    public_ready && SitePlay::of_avatar(state, player, avatar, true).atlas_plays(state).is_empty()
}

fn filter_squares(mut candidates: u32, eligible: impl Fn(usize) -> bool) -> u32 {
    let mut result = 0;
    while candidates != 0 {
        let sq = candidates.trailing_zeros() as usize;
        candidates &= candidates - 1;
        if eligible(sq) {
            result |= bit(sq as u8);
        }
    }
    result
}

pub(crate) fn offer_atlas_sites(state: &GameState, player: PlayerId, avatar: &Unit, out: &mut Vec<Action>) {
    let spots = SitePlay::of_avatar(state, player, avatar, true).atlas_plays(state);
    if spots.is_empty() && can_reveal_unplayable_top(state, player, avatar) {
        out.push(Action::activate(avatar.id, Activation::RevealAtlas));
    }
    out.extend(spots.into_iter().map(|spot| spot.action(None)));
}

fn place_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    site: Site,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    install_site::<TRACE, R>(state, site, false, registry, trace);
    crate::catalog::equipment_rules::level_artifacts_matching_cost(state, site.owner, site.physical_card());
}

pub(crate) fn replace_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    site: Site,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    install_site::<TRACE, R>(state, site, true, registry, trace);
    finish_site_play::<TRACE, R>(state, registry, trace);
}

pub(crate) fn install_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut site: Site,
    replacing: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let sq = site.sq;
    let player = site.controller;
    let silenced_before = state.site_silence_mask();
    site.entered_at = state.effect_timestamp();
    if site.card.terrain_rule() == Some(crate::generated_rule_permissions::TerrainRule::SilenceMortalsAsBeasts) {
        site.bower_after = Some(state.next_id.wrapping_sub(1));
    }
    if site.card.site_transform().is_some() {
        site.entered_turn = Some(state.turn);
    }
    let was_void = state.sites[sq as usize].is_none();
    if let Some(existing) = state.sites[sq as usize] {
        if let Some((card,owner)) = existing.foundation.and_then(|base|base.physical) {
            state.players[owner as usize].banished.push(card);
        }
        if let Some(SiteStack::Crown { group, .. }) = site.card.site_stack() && site.copy_card.is_none() && existing.card.site_stack() == Some(SiteStack::Foundation { group })
            && !existing.is_rubble && !state.site_is_silenced(sq) {
            site.foundation = Some(crate::state::Foundation {
                printed: existing.card, physical: Some((existing.physical_card(),existing.owner)),
            });
        } else if existing.replaceable_rubble() {
            if existing.copy_card.is_some() {
                state.players[existing.owner as usize]
                    .banished
                    .push(existing.physical_card());
            }
        } else if replacing {
            state.players[usize::from(existing.owner)]
                .banished
                .push(existing.physical_card());
        } else if mirage_replaces(existing, player, site.card) {
            state.players[player as usize]
                .hand
                .push(existing.physical_card());
        } else if site.card.placement() == Some(SitePlacement::ReplaceEliteOrUnique)
            && !existing.is_rubble
            && matches!(existing.card.def().rarity, crate::cards::Rarity::Elite | crate::cards::Rarity::Unique)
        {
            site.controller = existing.controller;
            state.players[usize::from(existing.owner)]
                .banished
                .push(existing.physical_card());
        }
    }
    forget_uses(state, sq);
    state.sites[sq as usize] = Some(site);
    if was_void {
        fill_void(state, sq);
    }
    if crate::courts::site_is_disabled(state, &site) {
        state.sites[sq as usize].as_mut().expect("new site").ward = false;
    }
    let silenced_after = state.site_silence_mask();
    crate::sites::rules::after_site_played::<TRACE>(state, site, silenced_before, silenced_after, trace);
    if site.foundation.is_some_and(|base| base.physical.is_some()) && silenced_after & bit(sq)==0
        && let Some(SiteStack::Crown { draw, may_cast_free, .. }) = site.card.site_stack() {
            crate::engine::draw_spellbook(state,player,draw.into());
            if may_cast_free { crate::revelation::tower(state,player); }
        }
    if silenced_after & bit(sq) == 0 && !state.acid_rain_at(sq) {
        let ctx = EffectCtx {
            source_card: site.card,
            source_unit: None,
            controller: player,
            sq,
            region: Region::Surface,
            target_unit: None,
            target_sq: None,
        };
        fire_genesis::<TRACE, R>(state, &ctx, registry, trace);
    }
    crate::cemetery::on_site_played(state, player, site);
    if state.site_affinity_choice.is_none()
        && state.site_genesis.is_none()
        && state.stealth_genesis.is_none()
        && state.river_look.is_none()
        && state.trap_reactivation.is_none()
        && state.flood_choice.is_none()
        && crate::resolution::draw::pending(state).is_none()
        && crate::random::pending(state).is_none()
    {
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
}

/// The earth a site needs for the Geomancer's Rubble, printed or borrowed.
fn rubble_after_earth(state: &GameState, avatar: &Unit) -> Option<u8> {
    crate::abilities_layer::rule(state, avatar, |card| match card.atlas_play() {
        Some(AtlasPlay::ReplaceRubble { fill_void_after_earth }) => Some(fill_void_after_earth),
        _ => None,
    })
}

fn rubble_choices(state: &GameState, avatar: u16) -> u32 {
    let Some(index) = state.unit_index(avatar) else {
        return 0;
    };
    let avatar = &state.units[index];
    let candidates = adjacent_area(avatar.sq, state.edges_connected());
    filter_squares(candidates & !reserved_voids(state), |sq| state.sites[sq].is_none())
}

pub(crate) fn offer_rubble(state: &GameState, out: &mut Vec<Action>) {
    let Some(avatar) = state.storyline.rubble_choice() else {
        return;
    };
    let mut choices = rubble_choices(state, avatar);
    while choices != 0 {
        let sq = choices.trailing_zeros() as u8;
        choices &= choices - 1;
        out.push(Action::ChooseSquare { sq: Some(sq) });
    }
}

/// A new site hasn't used anything yet, whatever the last site here did.
fn forget_uses(state: &mut GameState, sq: u8) {
    if let Some(mods) = state.site_modifiers.as_mut() {
        mods.dark_alley_first.retain(|&(at, _)| at != sq);
    }
}

/// A site now fills the void at `sq`, so what was in the void is atop it.
fn fill_void(state: &mut GameState, sq: u8) {
    for unit in &mut state.units {
        if unit.sq == sq && unit.region == Region::Void {
            unit.region = Region::Surface;
        }
    }
    for artifact in &mut state.artifacts {
        if artifact.sq == sq && artifact.region == Region::Void {
            artifact.region = Region::Surface;
        }
    }
}

pub(crate) fn create_rubble(state: &mut GameState, player: PlayerId, sq: u8) {
    forget_uses(state, sq);
    let was_void = state.sites[sq as usize].replace(Site::rubble(player, sq)).is_none();
    if was_void {
        fill_void(state, sq);
    }
}

pub(crate) fn rubble_source(state: &GameState, player: PlayerId, action: Action) -> Option<crate::cards::CardId> {
    let avatar = state.storyline.rubble_choice()?;
    let Action::ChooseSquare { sq: Some(sq) } = action else { return None };
    if player != state.active_player
        || sq as usize >= state.sites.len()
        || rubble_choices(state, avatar) & bit(sq) == 0
    {
        return None;
    }
    Some(state.units[state.unit_index(avatar)?].card)
}

pub(crate) fn choose_rubble(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
) -> Result<(), &'static str> {
    let Action::ChooseSquare { sq: Some(sq) } = action else {
        return Err("choose a square for Rubble");
    };
    if rubble_source(state, player, action).is_none() {
        return Err("illegal Rubble square");
    }
    create_rubble(state, player, sq);
    state.storyline.finish_rubble_choice();
    Ok(())
}

pub(crate) fn finish_site_play<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        state.river_look = None;
        state.trap_reactivation = None;
        state.site_affinity_choice = None;
        state.site_genesis = None;
        state.overflow_choice = None;
        crate::storyline::cancel(state);
        return;
    }
    if let Some(deaths) = state.death_flow.as_mut() {
        deaths.finish_site_play |= state.site_genesis.is_some() || !state.storyline.is_empty();
        return;
    }
    if state.site_genesis.is_some() {
        // The rest of the site's Genesis follows any other choice that the site opened.
        // An attack was there before the site.
        if Window::pending(state).is_some_and(|open| open != Window::Combat)
            || state.trap_reactivation.is_some()
            || crate::catalog::spell_sequences::site_pending(state)
        {
            return;
        }
        let genesis = state.site_genesis.take().expect("pending site Genesis");
        if !genesis.advance::<TRACE, R>(state, registry, trace) {
            return;
        }
        if state.phase == Phase::Over {
            finish_site_play::<TRACE, R>(state, registry, trace);
            return;
        }
    }
    crate::storyline::resume::<TRACE, R>(state, registry, trace);
}

impl SiteFollowUp {
    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        match self {
            Self::Pathfinder { avatar, sq } => {
                if let Some(&Unit { controller, card, .. }) = state.unit_index(avatar).map(|index| &state.units[index]) {
                    crate::catalog::site_triggers::walk_to_site::<TRACE, R>(state, controller, card, sq, registry, trace);
                }
            }
            Self::Geomancer { avatar, sq, earth } => {
                if state.sites[sq as usize]
                    .is_some_and(|site| !site.is_rubble && !crate::courts::site_is_disabled(state, &site) && state.site_affinity(&site, &crate::sites::rules::water_auras(state), &mut None).earth >= earth)
                {
                    let choices = rubble_choices(state, avatar);
                    if choices.is_power_of_two() {
                        create_rubble(state, state.active_player, choices.trailing_zeros() as u8);
                    } else if choices != 0 {
                        state.finish_later(Waiting::Site(Self::ChooseRubble { avatar }));
                    }
                }
            }
            Self::Druid { avatar, player, at, token } => {
                let at = state.unit_index(avatar).map_or(at, |index| {
                    let unit = &state.units[index];
                    Loc { sq: unit.sq, region: unit.region }
                });
                if let Some(id) = crate::effects::place_token(state, token, player, at.sq, at.region) {
                    crate::engine::finish_minion_entry::<TRACE, R>(state, id, registry, trace);
                }
            }
            Self::MayPlayFromHand { player, card } => {
                OverflowChoice::offer(state, player, card);
                if state.overflow_choice.is_none() {
                    check_state_based_with::<TRACE, R>(state, registry, trace);
                }
            }
            Self::SettlersEntry { unit, sq } => {
                crate::catalog::genesis_zones::settlers_arrive::<TRACE, R>(state, unit, sq, registry, trace);
            }
            Self::ChooseRubble { .. } => unreachable!("waits for the player"),
        }
    }
}

pub(crate) fn bloom_genesis<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(temporary) = crate::generated_cards::temporary_genesis_affinity(ctx.source_card) else {
        return false;
    };
    if let Some(site) = state.sites[ctx.sq as usize]
        .as_mut()
        .filter(|site| site.card == ctx.source_card)
    {
        site.temporary_affinity.add(temporary);
        if TRACE {
            trace.push(TraceHit {
                card: ctx.source_card,
                controller: ctx.controller,
                hook_kind: HookKind::Genesis,
            });
        }
    }
    true
}
