use crate::cards::{CardId, Element};
use crate::ecs::world::Player;
use crate::grid::Loc;
use crate::state::Phase;

/// Who is reading a projected event stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Viewer {
    /// One seated player (sees own hand and public facts).
    Seat(Player),
    /// Public observer; `revealed_hands` enables opt-in hand visibility per seat.
    Spectator {
        /// Whether each seat's hand is visible to this spectator.
        revealed_hands: [bool; 2],
    },
}

impl Viewer {
    /// Public-only spectator with both hands hidden.
    pub const fn spectator() -> Self {
        Self::Spectator {
            revealed_hands: [false; 2],
        }
    }

    /// Spectator with explicit per-seat hand visibility.
    pub const fn spectator_with_hands(revealed_hands: [bool; 2]) -> Self {
        Self::Spectator { revealed_hands }
    }
}

impl From<Player> for Viewer {
    fn from(player: Player) -> Self {
        Self::Seat(player)
    }
}

/// Self-describing handle for an entity in the realm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "ecs-replay", serde(rename_all = "snake_case"))]
pub enum EntityRef {
    /// A unit (avatar or minion) identified by live ID.
    Unit(u16),
    /// An artifact identified by live ID.
    Artifact(u16),
    /// An aura identified by live ID.
    Aura(u16),
    /// A site identified by its board square (`0..20`).
    Site(u8),
}

/// Position of an entity in the realm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(rename_all = "snake_case"))]
pub enum Placement {
    /// Single square and region (ordinary units and artifacts).
    Loc(Loc),
    /// Single board square (sites).
    Square(u8),
    /// Multi-square bitmask (auras and oversized footprints).
    Area(u32),
}

/// Game zone in Sorcery: Contested Realm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum Zone {
    /// Player's spellbook pile.
    Spellbook,
    /// Player's atlas pile.
    Atlas,
    /// Player's hand.
    Hand,
    /// In play in the realm at a placement.
    Realm(Placement),
    /// Player's cemetery pile.
    Cemetery,
    /// Banished zone.
    Banished,
    /// Registered collection outside the main piles.
    Collection,
    /// Removed from the game (e.g. token spawn or departure).
    Removed,
}

impl Zone {
    /// True when cards in this zone are public to all viewers.
    pub const fn is_public(self) -> bool {
        matches!(self, Self::Realm(_) | Self::Cemetery | Self::Banished)
    }
}

/// One projected fact emitted during a committed session revision.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub struct Event {
    /// The `Session::revision()` produced by the submission that emitted this event.
    pub revision: u64,
    /// What happened, already redacted for the requested [Viewer].
    #[cfg_attr(feature = "ecs-replay", serde(flatten))]
    pub kind: EventKind,
}

/// Discriminated event payload.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "type", rename_all = "snake_case"))]
#[non_exhaustive]
pub enum EventKind {
    /// Turn number, active seat, or phase changed.
    Phase {
        /// Current turn counter.
        turn: u16,
        /// Active seat for this turn.
        active: Player,
        /// Current turn phase.
        phase: Phase,
    },
    /// A card or entity changed game zones.
    /// `card` is `None` when hidden from the requesting [Viewer].
    ZoneMove {
        /// Card owner.
        owner: Player,
        /// Card identity, or `None` when redacted for the viewer.
        card: Option<CardId>,
        /// Live realm handle when entering or leaving the realm.
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
        entity: Option<EntityRef>,
        /// Origin zone.
        from: Zone,
        /// Destination zone.
        to: Zone,
    },
    /// An on-board state transition on an existing entity.
    EntityUpdate {
        /// Affected entity.
        entity: EntityRef,
        /// Specific change applied.
        change: EntityChange,
    },
    /// A numeric value changed on a player or entity.
    ValueDelta {
        /// Owner of the changed value.
        target: ValueTarget,
        /// Which value changed.
        kind: ValueKind,
        /// Signed change (`after - before`).
        delta: i16,
        /// New value after the change.
        value: i16,
    },
    /// The match reached a terminal state.
    Outcome {
        /// Winning seat, or `None` for a draw.
        winner: Option<Player>,
        /// Why the match ended.
        reason: EndReason,
    },
}

/// Specific transition on an existing realm entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "type", rename_all = "snake_case"))]
#[non_exhaustive]
pub enum EntityChange {
    /// Entity relocated in the realm.
    Moved {
        /// Previous placement.
        from: Placement,
        /// New placement.
        to: Placement,
    },
    /// Entity tapped or untapped.
    Tapped {
        /// True when tapped, false when untapped.
        tapped: bool,
    },
    /// Entity changed controller.
    Controller {
        /// New controlling seat.
        controller: Player,
    },
    /// Unit or artifact was picked up (`Some(carrier_id)`) or dropped (`None`).
    CarriedBy {
        /// Live unit ID of the carrier, or `None` when dropped.
        carrier: Option<u16>,
    },
    /// Unit transformed into another card while keeping its entity ID.
    Transformed {
        /// Previous card identity.
        from: CardId,
        /// New card identity.
        to: CardId,
    },
    /// Avatar entered or left Death's Door.
    DeathsDoor {
        /// True when at Death's Door.
        active: bool,
    },
}

/// Owner of a [EventKind::ValueDelta].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(rename_all = "snake_case"))]
pub enum ValueTarget {
    /// A seated player.
    Player(Player),
    /// A realm entity.
    Entity(EntityRef),
}

/// Numeric metric tracked by [EventKind::ValueDelta].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum ValueKind {
    /// Player life total (from their avatar).
    Life,
    /// Player available mana.
    Mana,
    /// Player elemental threshold for one element.
    Threshold(Element),
    /// Marked damage on a non-avatar unit.
    Damage,
}

/// Why a match ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum EndReason {
    /// A seat won without deck exhaustion.
    Victory,
    /// The match ended through deck exhaustion.
    DeckOut,
    /// The rules ended the match with no winner.
    RulesDraw,
    /// A seat conceded the match.
    Concede,
}

use crate::engine::Action;
use crate::state::{GameState, Unit};
use smallvec::SmallVec;

#[derive(Clone, Debug)]
pub(super) struct RawEvent {
    pub(super) revision: u64,
    pub(super) kind: EventKind,
}

impl RawEvent {
    pub(super) fn project(&self, viewer: Viewer) -> Event {
        let kind = match &self.kind {
            EventKind::ZoneMove {
                owner,
                card,
                entity,
                from,
                to,
            } => {
                let visible = from.is_public()
                    || to.is_public()
                    || match viewer {
                        Viewer::Seat(seat) => seat == *owner,
                        Viewer::Spectator { revealed_hands } => {
                            let seat = usize::from(u8::from(*owner));
                            revealed_hands[seat] && (*from == Zone::Hand || *to == Zone::Hand)
                        }
                    };
                EventKind::ZoneMove {
                    owner: *owner,
                    card: if visible { *card } else { None },
                    entity: *entity,
                    from: *from,
                    to: *to,
                }
            }
            other => other.clone(),
        };
        Event {
            revision: self.revision,
            kind,
        }
    }
}

fn player(id: u8) -> Player {
    Player::try_from(id).expect("valid seat")
}

fn unit_placement(unit: &Unit) -> Placement {
    if unit.footprint.is_some() {
        Placement::Area(crate::ecs::geometry::square_mask(unit.footprint, unit.sq))
    } else {
        Placement::Loc(Loc {
            sq: unit.sq,
            region: unit.region,
        })
    }
}

struct ZoneEntry {
    owner: Player,
    card: CardId,
    entity: Option<EntityRef>,
    zone: Zone,
}

fn diff_pile(
    owner: Player,
    zone: Zone,
    before: &[CardId],
    after: &[CardId],
    departures: &mut SmallVec<[ZoneEntry; 8]>,
    arrivals: &mut SmallVec<[ZoneEntry; 8]>,
) {
    if before == after {
        return;
    }
    let prefix = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    let b = &before[prefix..];
    let a = &after[prefix..];
    let suffix = b.iter().rev().zip(a.iter().rev()).take_while(|(x, y)| x == y).count();
    let b = &b[..b.len() - suffix];
    let a = &a[..a.len() - suffix];
    if a.is_empty() {
        for &card in b {
            departures.push(ZoneEntry { owner, card, entity: None, zone });
        }
        return;
    }
    if b.is_empty() {
        for &card in a {
            arrivals.push(ZoneEntry { owner, card, entity: None, zone });
        }
        return;
    }
    let mut rem: SmallVec<[CardId; 16]> = SmallVec::from_slice(b);
    for &c in a {
        if let Some(pos) = rem.iter().position(|&x| x == c) {
            rem.swap_remove(pos);
        } else {
            arrivals.push(ZoneEntry { owner, card: c, entity: None, zone });
        }
    }
    for card in rem {
        departures.push(ZoneEntry { owner, card, entity: None, zone });
    }
}

pub(super) fn diff_states(
    revision: u64,
    before: &GameState,
    after: &GameState,
    _action: Option<Action>,
    out: &mut Vec<RawEvent>,
) {
    let push = |out: &mut Vec<RawEvent>, kind: EventKind| {
        out.push(RawEvent { revision, kind });
    };

    // 1. Phase / turn transitions.
    if (before.turn, before.active_player, before.phase)
        != (after.turn, after.active_player, after.phase)
    {
        push(
            out,
            EventKind::Phase {
                turn: after.turn,
                active: player(after.active_player),
                phase: after.phase,
            },
        );
    }

    // 2. Collect zone departures and arrivals across piles and realm entities.
    let mut departures: SmallVec<[ZoneEntry; 8]> = SmallVec::new();
    let mut arrivals: SmallVec<[ZoneEntry; 8]> = SmallVec::new();

    for seat in 0..2u8 {
        let p = player(seat);
        let bp = &before.players[seat as usize];
        let ap = &after.players[seat as usize];

        for (zone, b_slice, a_slice) in [
            (Zone::Hand, bp.hand.as_slice(), ap.hand.as_slice()),
            (Zone::Spellbook, bp.spellbook.as_slice(), ap.spellbook.as_slice()),
            (Zone::Atlas, bp.atlas.as_slice(), ap.atlas.as_slice()),
            (Zone::Cemetery, bp.cemetery.as_slice(), ap.cemetery.as_slice()),
            (Zone::Banished, bp.banished.as_slice(), ap.banished.as_slice()),
            (Zone::Collection, bp.collection.as_slice(), ap.collection.as_slice()),
        ] {
            diff_pile(p, zone, b_slice, a_slice, &mut departures, &mut arrivals);
        }
    }

    // Units: departures, arrivals, and in-place updates.
    let mut entity_updates: SmallVec<[EventKind; 8]> = SmallVec::new();
    for bu in &before.units {
        if let Some(au) = after.units.iter().find(|u| u.id == bu.id) {
            let entity = EntityRef::Unit(au.id);
            let b_pos = unit_placement(bu);
            let a_pos = unit_placement(au);
            if b_pos != a_pos {
                entity_updates.push(EventKind::EntityUpdate {
                    entity,
                    change: EntityChange::Moved { from: b_pos, to: a_pos },
                });
            }
            if bu.tapped != au.tapped {
                entity_updates.push(EventKind::EntityUpdate {
                    entity,
                    change: EntityChange::Tapped { tapped: au.tapped },
                });
            }
            if bu.controller != au.controller {
                entity_updates.push(EventKind::EntityUpdate {
                    entity,
                    change: EntityChange::Controller { controller: player(au.controller) },
                });
            }
            if bu.carried_by != au.carried_by {
                entity_updates.push(EventKind::EntityUpdate {
                    entity,
                    change: EntityChange::CarriedBy { carrier: au.carried_by },
                });
            }
            if bu.card != au.card {
                entity_updates.push(EventKind::EntityUpdate {
                    entity,
                    change: EntityChange::Transformed { from: bu.card, to: au.card },
                });
            }
            if bu.deaths_door != au.deaths_door {
                entity_updates.push(EventKind::EntityUpdate {
                    entity,
                    change: EntityChange::DeathsDoor { active: au.deaths_door },
                });
            }
            if !au.is_avatar && bu.damage != au.damage {
                entity_updates.push(EventKind::ValueDelta {
                    target: ValueTarget::Entity(entity),
                    kind: ValueKind::Damage,
                    delta: au.damage - bu.damage,
                    value: au.damage,
                });
            }
        } else {
            departures.push(ZoneEntry {
                owner: player(bu.owner),
                card: bu.card,
                entity: Some(EntityRef::Unit(bu.id)),
                zone: Zone::Realm(unit_placement(bu)),
            });
        }
    }
    for au in &after.units {
        if !before.units.iter().any(|u| u.id == au.id) {
            arrivals.push(ZoneEntry {
                owner: player(au.owner),
                card: au.card,
                entity: Some(EntityRef::Unit(au.id)),
                zone: Zone::Realm(unit_placement(au)),
            });
        }
    }

    // Artifacts: departures, arrivals, and in-place updates.
    for ba in &before.artifacts {
        if let Some(aa) = after.artifacts.iter().find(|a| a.id == ba.id) {
            let entity = EntityRef::Artifact(aa.id);
            let b_pos = Placement::Loc(Loc { sq: ba.sq, region: ba.region });
            let a_pos = Placement::Loc(Loc { sq: aa.sq, region: aa.region });
            if b_pos != a_pos {
                entity_updates.push(EventKind::EntityUpdate {
                    entity,
                    change: EntityChange::Moved { from: b_pos, to: a_pos },
                });
            }
            if ba.tapped != aa.tapped {
                entity_updates.push(EventKind::EntityUpdate {
                    entity,
                    change: EntityChange::Tapped { tapped: aa.tapped },
                });
            }
            if let Some(controller) = after.artifact_controller(aa)
                && before.artifact_controller(ba) != Some(controller)
            {
                entity_updates.push(EventKind::EntityUpdate {
                    entity,
                    change: EntityChange::Controller { controller: player(controller) },
                });
            }
            if ba.carried_by != aa.carried_by {
                entity_updates.push(EventKind::EntityUpdate {
                    entity,
                    change: EntityChange::CarriedBy { carrier: aa.carried_by },
                });
            }
        } else {
            departures.push(ZoneEntry {
                owner: player(ba.owner),
                card: ba.card,
                entity: Some(EntityRef::Artifact(ba.id)),
                zone: Zone::Realm(Placement::Loc(Loc { sq: ba.sq, region: ba.region })),
            });
        }
    }
    for aa in &after.artifacts {
        if !before.artifacts.iter().any(|a| a.id == aa.id) {
            arrivals.push(ZoneEntry {
                owner: player(aa.owner),
                card: aa.card,
                entity: Some(EntityRef::Artifact(aa.id)),
                zone: Zone::Realm(Placement::Loc(Loc { sq: aa.sq, region: aa.region })),
            });
        }
    }

    // Auras: departures, arrivals, and in-place updates.
    for ba in &before.auras {
        if let Some(aa) = after.auras.iter().find(|a| a.id == ba.id) {
            let entity = EntityRef::Aura(aa.id);
            if ba.sq_mask != aa.sq_mask {
                entity_updates.push(EventKind::EntityUpdate {
                    entity,
                    change: EntityChange::Moved {
                        from: Placement::Area(ba.sq_mask),
                        to: Placement::Area(aa.sq_mask),
                    },
                });
            }
            if before.unanimated_aura_controller(ba) != after.unanimated_aura_controller(aa) {
                entity_updates.push(EventKind::EntityUpdate {
                    entity,
                    change: EntityChange::Controller {
                        controller: player(after.unanimated_aura_controller(aa)),
                    },
                });
            }
        } else {
            departures.push(ZoneEntry {
                owner: player(ba.owner),
                card: ba.card,
                entity: Some(EntityRef::Aura(ba.id)),
                zone: Zone::Realm(Placement::Area(ba.sq_mask)),
            });
        }
    }
    for aa in &after.auras {
        if !before.auras.iter().any(|a| a.id == aa.id) {
            arrivals.push(ZoneEntry {
                owner: player(aa.owner),
                card: aa.card,
                entity: Some(EntityRef::Aura(aa.id)),
                zone: Zone::Realm(Placement::Area(aa.sq_mask)),
            });
        }
    }

    // Sites: departures, arrivals, and in-place updates.
    for sq in 0..20usize {
        let entity = EntityRef::Site(sq as u8);
        let zone = Zone::Realm(Placement::Square(sq as u8));
        match (&before.sites[sq], &after.sites[sq]) {
            (Some(bs), Some(as_)) if bs.entered_at == as_.entered_at && bs.card == as_.card => {
                if bs.tapped != as_.tapped {
                    entity_updates.push(EventKind::EntityUpdate {
                        entity,
                        change: EntityChange::Tapped { tapped: as_.tapped },
                    });
                }
                if bs.controller != as_.controller {
                    entity_updates.push(EventKind::EntityUpdate {
                        entity,
                        change: EntityChange::Controller { controller: player(as_.controller) },
                    });
                }
            }
            (b_opt, a_opt) => {
                if let Some(bs) = b_opt {
                    departures.push(ZoneEntry {
                        owner: player(bs.owner),
                        card: bs.card,
                        entity: Some(entity),
                        zone,
                    });
                }
                if let Some(as_) = a_opt {
                    arrivals.push(ZoneEntry {
                        owner: player(as_.owner),
                        card: as_.card,
                        entity: Some(entity),
                        zone,
                    });
                }
            }
        }
    }

    // Pair departures with arrivals by (owner, card).
    let mut used_arrivals: SmallVec<[bool; 8]> = smallvec::smallvec![false; arrivals.len()];
    for dep in &departures {
        if let Some(idx) = arrivals
            .iter()
            .enumerate()
            .position(|(i, arr)| !used_arrivals[i] && arr.owner == dep.owner && arr.card == dep.card)
        {
            used_arrivals[idx] = true;
            let arr = &arrivals[idx];
            push(
                out,
                EventKind::ZoneMove {
                    owner: dep.owner,
                    card: Some(dep.card),
                    entity: arr.entity.or(dep.entity),
                    from: dep.zone,
                    to: arr.zone,
                },
            );
        } else {
            push(
                out,
                EventKind::ZoneMove {
                    owner: dep.owner,
                    card: Some(dep.card),
                    entity: dep.entity,
                    from: dep.zone,
                    to: Zone::Removed,
                },
            );
        }
    }
    for (i, arr) in arrivals.iter().enumerate() {
        if !used_arrivals[i] {
            push(
                out,
                EventKind::ZoneMove {
                    owner: arr.owner,
                    card: Some(arr.card),
                    entity: arr.entity,
                    from: Zone::Removed,
                    to: arr.zone,
                },
            );
        }
    }

    // 3. Emit in-place entity updates and unit damage deltas.
    for kind in entity_updates {
        push(out, kind);
    }

    // 4. Player value deltas (Life, Mana, Thresholds).
    for seat in 0..2u8 {
        let target = ValueTarget::Player(player(seat));
        if let (Some(bu), Some(au)) = (before.avatar_of(seat), after.avatar_of(seat)) {
            if bu.life != au.life {
                push(
                    out,
                    EventKind::ValueDelta {
                        target,
                        kind: ValueKind::Life,
                        delta: au.life - bu.life,
                        value: au.life,
                    },
                );
            }
        }
        let bm = before.available_mana(seat) as i16;
        let am = after.available_mana(seat) as i16;
        if bm != am {
            push(
                out,
                EventKind::ValueDelta {
                    target,
                    kind: ValueKind::Mana,
                    delta: am - bm,
                    value: am,
                },
            );
        }
        let bt = before.thresholds_of(seat);
        let at = after.thresholds_of(seat);
        for (el, b_val, a_val) in [
            (Element::Air, bt.air, at.air),
            (Element::Earth, bt.earth, at.earth),
            (Element::Fire, bt.fire, at.fire),
            (Element::Water, bt.water, at.water),
        ] {
            if b_val != a_val {
                push(
                    out,
                    EventKind::ValueDelta {
                        target,
                        kind: ValueKind::Threshold(el),
                        delta: a_val as i16 - b_val as i16,
                        value: a_val as i16,
                    },
                );
            }
        }
    }

    // 5. Terminal outcome.
    let was_over = before.winner.is_some() || before.decked_out || before.phase == Phase::Over;
    let is_over = after.winner.is_some() || after.decked_out || after.phase == Phase::Over;
    if !was_over && is_over {
        let reason = if after.decked_out {
            EndReason::DeckOut
        } else if after.winner.is_some() {
            EndReason::Victory
        } else {
            EndReason::RulesDraw
        };
        push(
            out,
            EventKind::Outcome {
                winner: after.winner.map(player),
                reason,
            },
        );
    }
}
