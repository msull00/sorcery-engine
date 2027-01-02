//! Where a player can play a site. An ability or effect says where any site can go. The site's own rule can add
//! squares ("to any corner") or make room between two sites ("pull apart"), but only in the area that the ability or
//! effect names. One answer serves the Avatars, the minions and the spells that play sites.

use crate::cards::{CardId, CardType, Rarity};
use crate::catalog::rift::{RiftDirection, RiftShift, legal_shifts};
use crate::ecs::geometry::squares;
use crate::effects::{HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, Activation, PullApartSource};
use crate::generated_rule_permissions::{SitePlacement, SiteStack};
use crate::grid::{ALL_SQUARES_MASK, GRID_H, GRID_W, NUM_SQUARES, Region, adjacent_area, bit, nearby_mask, sq_of};
use crate::sites::play::{
    avatar_site_mask, can_play_hand_site, edge_safe_squares, install_site, is_mirror, mirage_replaces, mirror_copy,
    take_site_from_hand,
};
use crate::state::{GameState, PlayerId, Site, Unit};

/// What a played site has to be next to.
#[derive(Clone, Copy)]
pub(crate) enum Anchor {
    Square(u8),
    /// The site on this square. It can move when a row makes room.
    Site(u8),
    /// A unit, which a moving site takes along.
    Unit(Unit),
}

impl Anchor {
    fn square(self) -> u8 {
        match self {
            Self::Square(sq) | Self::Site(sq) => sq,
            Self::Unit(unit) => unit.sq,
        }
    }

    pub(crate) fn after(self, shift: &RiftShift) -> u8 {
        let moves = match self {
            Self::Square(_) => false,
            Self::Site(_) => true,
            Self::Unit(unit) => unit.region != Region::Void && crate::ecs::geometry::rides_site(&unit),
        };
        if moves { shift.destination_of(self.square()) } else { self.square() }
    }
}

/// A permission to play a site.
#[derive(Clone, Copy)]
pub(crate) struct SitePlay {
    player: PlayerId,
    /// The squares where any site can go.
    open: u32,
    /// The squares that a site's own rule can add.
    added: u32,
    /// The squares where a row can be pulled apart.
    gaps: u32,
    beside: Option<Anchor>,
}

/// One way to play a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Spot {
    pub sq: u8,
    /// The nearby site that a Mirror Realm copies.
    pub copy_from: Option<u8>,
    /// Which way the row is pulled apart.
    pub direction: Option<RiftDirection>,
}

/// The rulebook says where the first site goes, whatever lets the player play it.
fn home(state: &GameState, player: PlayerId) -> Option<u8> {
    let avatar = state.avatar_of(player)?;
    (state.turn <= 2 && state.site_owner_mask(player) == 0).then_some(avatar.sq)
}

fn replaceable_rubble(state: &GameState, area: u32) -> u32 {
    keep(area, |sq| state.sites[usize::from(sq)].is_some_and(|site| site.replaceable_rubble()))
}

fn voids_and_rubble(state: &GameState, area: u32) -> u32 {
    keep(area, |sq| state.sites[usize::from(sq)].is_none()) | replaceable_rubble(state, area)
}

fn keep(area: u32, eligible: impl Fn(u8) -> bool) -> u32 {
    squares(area).filter(|&sq| eligible(sq)).fold(0, |mask, sq| mask | bit(sq))
}

impl SitePlay {
    fn nowhere(player: PlayerId) -> Self {
        Self { player, open: 0, added: 0, gaps: 0, beside: None }
    }

    fn within(self, area: u32) -> Self {
        Self { open: self.open & area, added: self.added & area, gaps: self.gaps & area, ..self }
    }

    /// Salt the Earth forbids any play.
    fn outside_salt(self, state: &GameState) -> Self {
        self.within(keep(ALL_SQUARES_MASK, |sq| !crate::catalog::site_modifiers::salt_the_earth_blocks_site_play(state, sq)))
    }

    /// "Play a site": next to the player's own sites, and wherever the site's own rule lets it go.
    fn with_open(state: &GameState, player: PlayerId, open: u32) -> Self {
        let area = home(state, player).map_or(ALL_SQUARES_MASK, bit);
        Self { player, open, added: area, gaps: area, beside: None }.outside_salt(state)
    }

    pub(crate) fn anywhere(state: &GameState, player: PlayerId) -> Self {
        Self::with_open(state, player, state.legal_site_mask(player))
    }

    /// "Play a site adjacent to this": into a void or onto Rubble.
    pub(crate) fn adjacent_to(state: &GameState, player: PlayerId, anchor: Anchor) -> Self {
        let area = adjacent_area(anchor.square(), state.edges_connected());
        // A site can't take the place of the site that it has to be next to.
        let added = if matches!(anchor, Anchor::Site(_)) { area & !bit(anchor.square()) } else { area };
        Self { player, open: voids_and_rubble(state, area), added, gaps: area, beside: Some(anchor) }.outside_salt(state)
    }

    /// "Play a site to an adjacent Rubble".
    pub(crate) fn onto_rubble(state: &GameState, player: PlayerId, sq: u8) -> Self {
        let open = replaceable_rubble(state, adjacent_area(sq, state.edges_connected()));
        Self { open, ..Self::nowhere(player) }.outside_salt(state)
    }

    /// An Avatar's ability, used by the Avatar or by another unit that has it.
    pub(crate) fn of_avatar(state: &GameState, player: PlayerId, avatar: &Unit, from_atlas: bool) -> Self {
        if avatar.silenced || !state.can_pay_tap_cost(avatar) {
            return Self::nowhere(player);
        }
        if !from_atlas {
            return if can_play_hand_site(avatar) && !avatar.card.plays_only_from_atlas() {
                Self::with_open(state, player, avatar_site_mask(state, player))
            } else {
                Self::nowhere(player)
            };
        }
        if avatar.card.plays_only_from_atlas() {
            let adjacent = Self::adjacent_to(state, player, Anchor::Unit(*avatar));
            return home(state, player).map_or(adjacent, |sq| adjacent.within(bit(sq)));
        }
        if avatar.card.replaces_rubble_from_atlas() {
            // Replacing Rubble isn't playing a site, so Salt the Earth allows it.
            let open = replaceable_rubble(state, adjacent_area(avatar.sq, state.edges_connected()));
            return Self { open, ..Self::nowhere(player) };
        }
        Self::nowhere(player)
    }

    pub(crate) fn open(&self) -> u32 { self.open }

    /// Whether the area allows any play. It doesn't depend on which site the player has.
    pub(crate) fn has_room(&self) -> bool {
        self.open | self.added | self.gaps != 0
    }

    fn shifts<'a>(&self, state: &'a GameState) -> impl Iterator<Item = (u8, RiftDirection)> + 'a {
        legal_shifts(state, self.gaps, self.beside)
    }

    /// The squares for this site as it is, or for a Mirror Realm that copies it.
    fn squares(&self, state: &GameState, card: CardId) -> u32 {
        let own_rule = |sq: u8| {
            let site = state.sites[usize::from(sq)];
            if let Some(SiteStack::Crown { group, .. }) = card.site_stack() {
                return site.is_some_and(|base| base.card.site_stack() == Some(SiteStack::Foundation { group })
                    && base.controller == self.player && !base.is_rubble && !state.site_is_silenced(sq));
            }
            match card.placement() {
                Some(SitePlacement::ReturnOwned) => site.is_some_and(|site| mirage_replaces(site, self.player, card)),
                Some(SitePlacement::ReplaceEliteOrUnique) => site.is_some_and(|site| !site.is_rubble
                    && matches!(site.card.def().rarity, Rarity::Elite | Rarity::Unique)),
                Some(SitePlacement::Corner) => {
                    [sq_of(0, 0), sq_of(GRID_W - 1, 0), sq_of(0, GRID_H - 1), sq_of(GRID_W - 1, GRID_H - 1)].contains(&sq)
                        && site.is_none_or(|site| site.replaceable_rubble())
                }
                _ => false,
            }
        };
        edge_safe_squares(state, card, self.open | keep(self.added & !self.open, own_rule))
    }

    /// Every way to play this site.
    pub(crate) fn spots(&self, state: &GameState, card: CardId) -> Vec<Spot> {
        let mut spots = Vec::new();
        if card.def().card_type != CardType::Site {
            return spots;
        }
        if !is_mirror(card) {
            if card.placement() == Some(SitePlacement::OpenRift) {
                spots.extend(self.shifts(state).map(|(sq, direction)| Spot { direction: Some(direction), ..Spot::plain(sq) }));
            }
            spots.extend(squares(self.squares(state, card)).map(Spot::plain));
            return spots;
        }
        // A Mirror Realm goes wherever the site that it copies could go.
        let wrap = state.edges_connected();
        let mut copies = [0; NUM_SQUARES];
        for source in state.sites.iter().flatten() {
            let near = nearby_mask(source.sq, wrap) & !bit(source.sq);
            for sq in squares(self.squares(state, source.card) & near) {
                copies[usize::from(sq)] |= bit(source.sq);
            }
        }
        for (sq, &sources) in copies.iter().enumerate() {
            spots.extend(squares(sources).map(|source| Spot { copy_from: Some(source), ..Spot::plain(sq as u8) }));
        }
        let rift = |site: &&Site| site.card.placement() == Some(SitePlacement::OpenRift);
        if state.sites.iter().flatten().any(|site| rift(&site)) {
            for (sq, direction) in self.shifts(state) {
                let Some(shift) = RiftShift::plan(state, sq, direction) else { continue };
                spots.extend(state.sites.iter().flatten().filter(rift)
                    .filter(|site| nearby_mask(sq, wrap) & bit(shift.destination_of(site.sq)) != 0)
                    .map(|site| Spot { sq, copy_from: Some(site.sq), direction: Some(direction) }));
            }
        }
        // With nothing to copy it is still a site.
        spots.extend(squares(self.squares(state, card)).filter(|&sq| copies[usize::from(sq)] == 0).map(Spot::plain));
        spots
    }

    pub(crate) fn allows(&self, state: &GameState, card: CardId, spot: Spot) -> bool {
        self.spots(state, card).contains(&spot)
    }

    /// The ways to play each of these sites from hand. Equal cards are offered once.
    pub(crate) fn hand_plays(&self, state: &GameState, wanted: impl Fn(CardId) -> bool) -> Vec<(usize, Spot)> {
        let hand = &state.players[usize::from(self.player)].hand;
        hand.iter().enumerate()
            .filter(|&(index, card)| wanted(*card) && !hand[..index].contains(card))
            .flat_map(|(index, &card)| self.spots(state, card).into_iter().map(move |spot| (index, spot)))
            .collect()
    }

    /// The ways to play the topmost site of the atlas.
    pub(crate) fn atlas_plays(&self, state: &GameState) -> Vec<Spot> {
        if state.has_no_atlas(self.player) { return Vec::new(); }
        state.players[usize::from(self.player)].atlas.last().map_or_else(Vec::new, |&card| self.spots(state, card))
    }
}

impl Spot {
    pub(crate) fn plain(sq: u8) -> Self {
        Self { sq, copy_from: None, direction: None }
    }

    /// The action that plays a site here from this hand slot, or from the atlas.
    pub(crate) fn action(self, hand_idx: Option<usize>) -> Action {
        let Self { sq, copy_from, direction } = self;
        match (direction, copy_from, hand_idx) {
            (Some(direction), ..) => Action::PullApart { source: PullApartSource::Site { hand_idx, copy_from }, sq, direction },
            (None, Some(source_sq), _) => Action::PlaySiteCopy { hand_idx, sq, source_sq },
            (None, None, Some(hand_idx)) => Action::AvatarPlaySite { hand_idx, sq },
            (None, None, None) => Action::AvatarPlayAtlasSite { sq },
        }
    }

    /// The ability of a unit that plays the topmost site of the atlas here.
    pub(crate) fn activation(self) -> Activation {
        let Self { sq, copy_from, direction } = self;
        match direction {
            Some(direction) => Activation::PlayAtlasInRift { sq, direction, copy_from },
            None => Activation::PlayAtlas { sq, copy_from },
        }
    }

    pub(crate) fn of_activation(ability: Activation) -> Option<Self> {
        match ability {
            Activation::PlayAtlas { sq, copy_from } => Some(Self { sq, copy_from, direction: None }),
            Activation::PlayAtlasInRift { sq, direction, copy_from } => Some(Self { sq, copy_from, direction: Some(direction) }),
            _ => None,
        }
    }

    pub(crate) fn of(action: Action) -> Option<(Option<usize>, Self)> {
        Some(match action {
            Action::AvatarPlaySite { hand_idx, sq } => (Some(hand_idx), Self::plain(sq)),
            Action::AvatarPlayAtlasSite { sq } => (None, Self::plain(sq)),
            Action::PlaySiteCopy { hand_idx, sq, source_sq } => (hand_idx, Self { copy_from: Some(source_sq), ..Spot::plain(sq) }),
            Action::PullApart { source: PullApartSource::Site { hand_idx, copy_from }, sq, direction } => {
                (hand_idx, Self { sq, copy_from, direction: Some(direction) })
            }
            _ => return None,
        })
    }

    /// The site as it enters here, and the row that moves to make room for it.
    pub(crate) fn enter<const TRACE: bool>(
        self, state: &GameState, player: PlayerId, card: CardId, trace: &mut Vec<TraceHit>,
    ) -> (Site, Option<RiftShift>) {
        let site = match self.copy_from {
            Some(source) => {
                let source = state.sites[usize::from(source)].expect("offered site to copy");
                let site = mirror_copy(card, player, self.sq, source);
                TraceHit::record::<TRACE>(trace, site.card, player, HookKind::SiteCopy);
                site
            }
            None => Site::played(card, player, self.sq),
        };
        (site, self.direction.map(|direction| RiftShift::plan(state, self.sq, direction).expect("offered shift")))
    }

    /// An effect plays a site here. The caller offered the spot and finishes the site play.
    pub(crate) fn play<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, player: PlayerId, hand_idx: Option<usize>, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        let seat = usize::from(player);
        let card = match hand_idx {
            Some(index) => state.players[seat].hand[index],
            None => *state.players[seat].atlas.last().expect("offered atlas site"),
        };
        let (mut site, shift) = self.enter::<TRACE>(state, player, card, trace);
        match hand_idx {
            Some(index) => take_site_from_hand(&mut state.players[seat], index, &site),
            None => {
                let (_, known) = state.players[seat].take_atlas_top().expect("offered atlas site");
                if site.face_down.is_some() {
                    site.trap_revealed = known;
                }
            }
        }
        if let Some(shift) = shift {
            shift.apply::<TRACE>(state, player, trace);
        }
        install_site::<TRACE, R>(state, site, false, registry, trace);
        crate::catalog::equipment_rules::level_artifacts_matching_cost(state, player, card);
    }
}
