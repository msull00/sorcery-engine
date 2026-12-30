//! Unit footprints and overlapping region membership on the realm grid.

use crate::cards::{CardId, Keywords};
use crate::engine::FootprintRotation;
use crate::grid::{
    CardinalDirection, GRID_H, GRID_W, Loc, NUM_SQUARES, Region, TerrainMasks, adjacent_area, adjacent_mask, bit, nearby_mask,
    reachable_masks_with_rules, sq_of, xy_of,
};
use crate::state::{GameState, PlayerId, Unit};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub enum Footprint {
    TwoByTwo,
    Horizontal,
    Vertical,
    Dynamic(FootprintOffsets),
    /// Previously occupied squares by depth. The current location is implicit.
    Expanding { above: u32, below: u32 },
    /// Every outer square of the realm; its anchor is always square 0.
    OuterRing,
    /// Every location in every region of every square; its anchor is always square 0.
    EveryLocation,
}

/// Signed portion offsets from an occupied anchor. Both axes use the
/// realm's longest dimension so a rotated shape fits the same representation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub struct FootprintOffsets([u32; 3]);

const OFFSET_RADIUS: isize = (GRID_W - 1) as isize;
const OFFSET_STRIDE: isize = 2 * OFFSET_RADIUS + 1;

impl FootprintOffsets {
    fn empty() -> Self {
        Self([0; 3])
    }

    fn insert(&mut self, (x, y): (isize, isize)) {
        debug_assert!(x.abs() <= OFFSET_RADIUS && y.abs() <= OFFSET_RADIUS);
        let index = ((y + OFFSET_RADIUS) * OFFSET_STRIDE + x + OFFSET_RADIUS) as usize;
        self.0[index / 32] |= 1 << (index % 32);
    }

    fn iter(self) -> impl Iterator<Item = (isize, isize)> {
        let [low, middle, high] = self.0.map(u128::from);
        let mut remaining = low | (middle << 32) | (high << 64);
        std::iter::from_fn(move || {
            if remaining == 0 {
                return None;
            }
            let index = remaining.trailing_zeros() as isize;
            remaining &= remaining - 1;
            Some((index % OFFSET_STRIDE - OFFSET_RADIUS, index / OFFSET_STRIDE - OFFSET_RADIUS))
        })
    }

    fn len(self) -> u32 {
        self.0.into_iter().map(u32::count_ones).sum()
    }
}

impl Footprint {
    pub fn for_entry(card: CardId) -> Option<Self> {
        use crate::generated_rule_permissions::BodyShape;
        if matches!(card.permanent_rule(), Some(crate::generated_rule_permissions::PermanentRule::OccupyAll {..})) {
            return Some(Self::EveryLocation);
        }
        match card.body_shape()? {
            BodyShape::Expand { .. } => Some(Self::Expanding { above: 0, below: 0 }),
            BodyShape::SquareTwoByTwo => Some(Self::TwoByTwo),
            BodyShape::OuterRing => Some(Self::OuterRing),
        }
    }

    pub(crate) fn rotated(self, rotation: FootprintRotation) -> Self {
        match (self, rotation) {
            (Self::Horizontal, FootprintRotation::Clockwise | FootprintRotation::Counterclockwise) => Self::Vertical,
            (Self::Vertical, FootprintRotation::Clockwise | FootprintRotation::Counterclockwise) => Self::Horizontal,
            (Self::Dynamic(parts), rotation) => {
                let mut turned = FootprintOffsets::empty();
                for (x, y) in parts.iter() {
                    turned.insert(rotate_about_anchor(x, y, rotation));
                }
                Self::Dynamic(turned)
            }
            _ => self,
        }
    }
}

impl FootprintRotation {
    pub(crate) fn direction(self, direction: CardinalDirection) -> CardinalDirection {
        const CLOCKWISE: [CardinalDirection; 4] = [
            CardinalDirection::North,
            CardinalDirection::East,
            CardinalDirection::South,
            CardinalDirection::West,
        ];
        let index = CLOCKWISE.iter().position(|&value| value == direction).unwrap();
        let turns = match self {
            Self::Clockwise => 1,
            Self::HalfTurn => 2,
            Self::Counterclockwise => 3,
        };
        CLOCKWISE[(index + turns) % CLOCKWISE.len()]
    }
}

const REGIONS: [Region; 4] = [
    Region::Surface,
    Region::Underground,
    Region::Underwater,
    Region::Void,
];

pub(crate) fn squares(mask: u32) -> impl Iterator<Item = u8> {
    let mut mask = mask;
    std::iter::from_fn(move || {
        if mask == 0 {
            return None;
        }
        let square = mask.trailing_zeros() as u8;
        mask &= mask - 1;
        Some(square)
    })
}

fn dimensions(footprint: Option<Footprint>) -> (usize, usize) {
    match footprint {
        None => (1, 1),
        Some(Footprint::TwoByTwo) => (2, 2),
        Some(Footprint::Horizontal) => (2, 1),
        Some(Footprint::Vertical) => (1, 2),
        Some(Footprint::Expanding { .. }) => (1, 1),
        Some(Footprint::Dynamic(_) | Footprint::OuterRing | Footprint::EveryLocation) => {
            unreachable!("rectangular footprint")
        }
    }
}

fn part_squares(anchor: u8, footprint: Option<Footprint>) -> impl Iterator<Item = u8> {
    let (rectangle, offsets) = match footprint {
        Some(Footprint::Dynamic(offsets)) => ((0, 0), offsets),
        Some(Footprint::Expanding { .. } | Footprint::OuterRing | Footprint::EveryLocation) => ((0, 0), FootprintOffsets::empty()),
        footprint => (dimensions(footprint), FootprintOffsets::empty()),
    };
    let (width, height) = rectangle;
    let (x, y) = xy_of(anchor);
    let mut ring = match footprint {
        Some(Footprint::Expanding { above, below }) => above | below | bit(anchor),
        Some(Footprint::OuterRing) => outer_ring_mask(),
        Some(Footprint::EveryLocation) => crate::grid::ALL_SQUARES_MASK,
        _ => 0,
    };
    let mut rectangular = 0..width * height;
    let mut dynamic = offsets.iter();
    std::iter::from_fn(move || {
        if ring != 0 {
            let square = ring.trailing_zeros() as u8;
            ring &= ring - 1;
            return Some(square);
        }
        if let Some(offset) = rectangular.next() {
            return Some(sq_of((x + offset % width) % GRID_W, (y + offset / width) % GRID_H));
        }
        dynamic.next().map(|offset| offset_square(anchor, offset))
    })
}

pub(crate) fn outer_ring_mask() -> u32 {
    (0..NUM_SQUARES as u8)
        .filter(|&sq| {
            let (x, y) = xy_of(sq);
            x == 0 || y == 0 || x == GRID_W - 1 || y == GRID_H - 1
        })
        .fold(0, |mask, sq| mask | bit(sq))
}

pub(crate) fn fits(anchor: u8, footprint: Option<Footprint>, wrap: bool) -> bool {
    if matches!(footprint, Some(Footprint::Expanding { .. })) {
        return usize::from(anchor) < NUM_SQUARES;
    }
    if matches!(footprint, Some(Footprint::OuterRing | Footprint::EveryLocation)) {
        return anchor == 0;
    }
    let (x, y) = xy_of(anchor);
    if y >= GRID_H {
        return false;
    }
    if let Some(Footprint::Dynamic(offsets)) = footprint {
        return if wrap {
            square_mask(footprint, anchor).count_ones() == offsets.len()
        } else {
            offsets.iter().all(|(dx, dy)| {
                (0..GRID_W as isize).contains(&(x as isize + dx))
                    && (0..GRID_H as isize).contains(&(y as isize + dy))
            })
        };
    }
    let (width, height) = dimensions(footprint);
    wrap || (x + width <= GRID_W && y + height <= GRID_H)
}

fn offset_square(anchor: u8, (dx, dy): (isize, isize)) -> u8 {
    let (x, y) = xy_of(anchor);
    sq_of(
        (x as isize + dx).rem_euclid(GRID_W as isize) as usize,
        (y as isize + dy).rem_euclid(GRID_H as isize) as usize,
    )
}

fn rotate_about_anchor(x: isize, y: isize, rotation: FootprintRotation) -> (isize, isize) {
    match rotation {
        FootprintRotation::Clockwise => (y, -x),
        FootprintRotation::HalfTurn => (-x, -y),
        FootprintRotation::Counterclockwise => (-y, x),
    }
}

/// Grow into a new adjacent square, keeping the anchor and every existing
/// portion in place. The caller checks the destination's terrain and region.
pub(crate) fn stretched(unit: &Unit, square: u8, wrap: bool) -> Option<Footprint> {
    if usize::from(square) >= NUM_SQUARES
        || occupied_squares(unit) & bit(square) != 0
        || unit.footprint == Some(Footprint::OuterRing)
    {
        return None;
    }
    let mut offsets = match unit.footprint {
        Some(Footprint::Dynamic(offsets)) => offsets,
        footprint => {
            let (width, height) = dimensions(footprint);
            let mut offsets = FootprintOffsets::empty();
            for y in 0..height {
                for x in 0..width {
                    offsets.insert((x as isize, y as isize));
                }
            }
            offsets
        }
    };
    let at = offsets.iter().find_map(|(dx, dy)| {
        let from = offset_square(unit.sq, (dx, dy));
        CardinalDirection::ALL.into_iter().find_map(|direction| {
            if direction.adjacent(from, wrap) != Some(square) {
                return None;
            }
            let (step_x, step_y) = match direction {
                CardinalDirection::East => (1, 0),
                CardinalDirection::West => (-1, 0),
                CardinalDirection::North => (0, 1),
                CardinalDirection::South => (0, -1),
            };
            let normalize = |coordinate: isize, size: usize| {
                if coordinate.abs() <= OFFSET_RADIUS {
                    coordinate
                } else {
                    coordinate.rem_euclid(size as isize)
                }
            };
            Some((normalize(dx + step_x, GRID_W), normalize(dy + step_y, GRID_H)))
        })
    })?;
    offsets.insert(at);
    let shape = Footprint::Dynamic(offsets);
    fits(unit.sq, Some(shape), wrap).then_some(shape)
}

#[derive(Clone, Copy)]
pub(crate) struct AvatarShrink {
    pub keep: u32,
    pub from: Loc,
    pub dest: Loc,
    pub shape: Option<Footprint>,
}

/// For each translation where the full shape cannot fit, retain one connected
/// component of legal portions. Keep every controller choice of maximum size.
pub(crate) fn avatar_shrinks(state: &GameState, unit: &Unit) -> Vec<AvatarShrink> {
    let Some(Footprint::Dynamic(offsets)) = unit.footprint else {
        return Vec::new();
    };
    let terrain = state.terrain_masks();
    let original = Loc {
        sq: unit.sq,
        region: unit.region,
    };
    let occupied = occupied_squares(unit);
    let mut allowed = terrain.locations(Region::Surface);
    if state.meets_entry_limit(unit) {
        allowed &= !terrain.three_power_entry_bans | occupied;
    }
    let mut best = 0;
    let mut choices = Vec::new();
    for y in -OFFSET_RADIUS..GRID_H as isize + OFFSET_RADIUS {
        for x in -OFFSET_RADIUS..GRID_W as isize + OFFSET_RADIUS {
            let mut projected = [None; NUM_SQUARES];
            let mut available = 0;
            for (dx, dy) in offsets.iter() {
                let (x, y) = (x + dx, y + dy);
                if (0..GRID_W as isize).contains(&x) && (0..GRID_H as isize).contains(&y) {
                    let dest = sq_of(x as usize, y as usize);
                    if allowed & bit(dest) != 0 {
                        projected[usize::from(dest)] = Some(offset_square(unit.sq, (dx, dy)));
                        available |= bit(dest);
                    }
                }
            }
            while available != 0 {
                let mut component = bit(available.trailing_zeros() as u8);
                loop {
                    let expanded = squares(component).fold(component, |mask, sq| {
                        mask | adjacent_mask(sq, false) & available
                    });
                    if expanded == component {
                        break;
                    }
                    component = expanded;
                }
                available &= !component;
                let count = component.count_ones();
                if count < best || count == offsets.len() {
                    continue;
                }
                if count > best {
                    choices.clear();
                    best = count;
                }
                let keep = squares(component).fold(0, |mask, dest| {
                    mask | bit(projected[usize::from(dest)].expect("projected component"))
                });
                let anchor = if keep & bit(unit.sq) != 0 {
                    unit.sq
                } else {
                    keep.trailing_zeros() as u8
                };
                let dest = squares(component)
                    .find(|&dest| projected[usize::from(dest)] == Some(anchor))
                    .expect("retained anchor projection");
                let (x, y) = xy_of(dest);
                let mut offsets = FootprintOffsets::empty();
                for sq in squares(component) {
                    let (px, py) = xy_of(sq);
                    offsets.insert((px as isize - x as isize, py as isize - y as isize));
                }
                choices.push(AvatarShrink {
                    keep,
                    from: portion_location(anchor, original, terrain),
                    dest: Loc {
                        sq: dest,
                        region: Region::Surface,
                    },
                    shape: (count > 1).then_some(Footprint::Dynamic(offsets)),
                });
            }
        }
    }
    // An Avatar with nowhere to stand in the realm can occupy a single Void
    // square, as it does before entering its first site.
    if choices.is_empty() {
        for old in squares(occupied) {
            for dest in squares(terrain.void) {
                choices.push(AvatarShrink {
                    keep: bit(old),
                    from: portion_location(old, original, terrain),
                    dest: Loc {
                        sq: dest,
                        region: Region::Void,
                    },
                    shape: None,
                });
            }
        }
    }
    choices
}

pub(crate) fn holds_artifact(state: &GameState, unit: &Unit, (sq, region): (u8, Region)) -> bool {
    if unit.footprint.is_none() {
        (unit.sq, unit.region) == (sq, region)
    } else if matches!(unit.footprint, Some(Footprint::Expanding { .. })) {
        // Its parts can be on both levels, whichever level the anchor is on.
        occupies(state, unit, Loc { sq, region })
    } else {
        occupied_squares(unit) & bit(sq) != 0 && cargo_region(state, unit, sq) == region
    }
}

pub(crate) fn cargo_region(state: &GameState, carrier: &Unit, sq: u8) -> Region {
    if carrier.footprint.is_none() {
        carrier.region
    } else {
        portion_region(carrier.region, state.sites[usize::from(sq)].is_none(), || {
            state.terrain_masks().water & bit(sq) != 0
        })
    }
}

/// Region of an artifact that stays at its square with its carrier while the sites change. Megamoeba can hold it above
/// or below ground there, so its own level decides.
pub(crate) fn held_region(state: &GameState, carrier: &Unit, artifact: &crate::state::Artifact) -> Region {
    if matches!(carrier.footprint, Some(Footprint::Expanding { .. })) {
        part_region(state, artifact.region, artifact.sq)
    } else {
        cargo_region(state, carrier, artifact.sq)
    }
}

/// Region of the part of `carrier` at `sq` on the same level as `level`.
pub(crate) fn part_region(state: &GameState, level: Region, sq: u8) -> Region {
    portion_region(level, state.sites[usize::from(sq)].is_none(), || state.terrain_masks().water & bit(sq) != 0)
}

/// The part of an expanding unit that a pseudopod to `to` started from. The anchor goes first when more than 1 part
/// can reach. A part that can take the step comes before one that's only close, since a wall can be between them.
pub(crate) fn pseudopod_start(state: &GameState, unit: &Unit, to: Loc) -> Loc {
    let anchor = Loc { sq: unit.sq, region: unit.region };
    if !expands(unit) {
        return anchor;
    }
    let above = |region| matches!(region, Region::Surface | Region::Void);
    let wrap = state.edges_connected();
    let near = if state.unit_keywords(unit).has(Keywords::AIRBORNE) {
        crate::grid::nearby_mask(to.sq, wrap)
    } else {
        crate::grid::adjacent_area(to.sq, wrap)
    };
    let reaches = |at: &Loc| if above(at.region) == above(to.region) { at.sq != to.sq && near & bit(at.sq) != 0 } else { at.sq == to.sq };
    let terrain = state.terrain_masks();
    let steps = |at: &Loc| {
        let part = Unit { footprint: None, ..at_anchor(unit, *at) };
        state.movement_masks(&part, terrain, 1)[to.region as usize] & bit(to.sq) != 0
    };
    let parts = || std::iter::once(anchor).chain(locations(state, unit));
    parts().filter(reaches).find(steps).or_else(|| parts().find(reaches)).unwrap_or(anchor)
}

pub(crate) fn translated_square(from: u8, to: u8, item: u8) -> u8 {
    let (x, y) = xy_of(from);
    let (a, b) = xy_of(to);
    let (i, j) = xy_of(item);
    sq_of((i + GRID_W - x + a) % GRID_W, (j + GRID_H - y + b) % GRID_H)
}

/// Offset of a physical portion from the rotated footprint's new anchor.
fn rotated_offset(unit: &Unit, part: u8, rotation: FootprintRotation) -> (isize, isize) {
    if matches!(unit.footprint, Some(Footprint::Expanding { .. })) {
        let (x, y) = xy_of(unit.sq);
        let (a, b) = xy_of(part);
        return rotate_about_anchor(a as isize - x as isize, b as isize - y as isize, rotation);
    }
    if let Some(Footprint::Dynamic(offsets)) = unit.footprint {
        let (dx, dy) = offsets.iter().find(|&offset| offset_square(unit.sq, offset) == part)
            .expect("rotated portion belongs to its footprint");
        return rotate_about_anchor(dx, dy, rotation);
    }
    let (x, y) = xy_of(unit.sq);
    let (px, py) = xy_of(part);
    let dx = (px + GRID_W - x) % GRID_W;
    let dy = (py + GRID_H - y) % GRID_H;
    let (width, height) = dimensions(unit.footprint);
    debug_assert!(dx < width && dy < height);
    let (x, y) = match rotation {
        FootprintRotation::Clockwise => (dy, width - 1 - dx),
        FootprintRotation::HalfTurn => (width - 1 - dx, height - 1 - dy),
        FootprintRotation::Counterclockwise => (height - 1 - dy, dx),
    };
    (x as isize, y as isize)
}

pub(crate) fn rotated_part(unit: &Unit, to: u8, part: u8, rotation: FootprintRotation) -> u8 {
    offset_square(to, rotated_offset(unit, part, rotation))
}

pub(crate) fn rotated_anchor(unit: &Unit, from: u8, to: u8, rotation: FootprintRotation) -> u8 {
    let (dx, dy) = rotated_offset(unit, from, rotation);
    offset_square(to, (-dx, -dy))
}

pub(crate) fn rotation_retains_regions(
    unit: &Unit,
    to: Loc,
    rotation: FootprintRotation,
    terrain: TerrainMasks,
) -> bool {
    let from = Loc { sq: unit.sq, region: unit.region };
    part_squares(unit.sq, unit.footprint).all(|sq| {
        let moved = rotated_part(unit, to.sq, sq, rotation);
        portion_location(sq, from, terrain).region == portion_location(moved, to, terrain).region
    })
}

pub(crate) fn translation_retains_regions(unit: &Unit, to: Loc, terrain: TerrainMasks) -> bool {
    let from = Loc { sq: unit.sq, region: unit.region };
    part_squares(from.sq, unit.footprint)
        .zip(part_squares(to.sq, unit.footprint))
        .all(|(a, b)| portion_location(a, from, terrain).region == portion_location(b, to, terrain).region)
}

/// A same-region teleport chooses the new anchor by mapping a physical portion to the destination.
pub(crate) fn rotated_teleport_anchor(
    state: &GameState,
    unit: &Unit,
    from: Loc,
    dest: Loc,
    rotation: FootprintRotation,
    terrain: TerrainMasks,
) -> Option<Loc> {
    let shape = unit.footprint?.rotated(rotation);
    if matches!(shape, Footprint::Expanding { .. } | Footprint::OuterRing | Footprint::EveryLocation) { return None; }
    let sq = rotated_anchor(unit, from.sq, dest.sq, rotation);
    let anchor = portion_location(sq, Loc { sq: unit.sq, region: unit.region }, terrain);
    (from.region == dest.region
        && legal_footprint_placement(state, unit, Some(shape), anchor, terrain)
        && rotation_retains_regions(unit, anchor, rotation, terrain))
    .then_some(anchor)
}

/// The anchor that puts a part of `unit` in `void` after 1 step in a single direction. The other parts move with it.
/// None if no part is next to that void, or another part can't go that way.
pub(crate) fn pulled_into_void(state: &GameState, unit: &Unit, void: u8) -> Option<Loc> {
    let terrain = state.terrain_masks();
    if unit.footprint.is_none() || expands(unit) {
        return Some(Loc { sq: void, region: Region::Void });
    }
    let origin = Loc { sq: unit.sq, region: unit.region };
    let occupied = occupied_squares(unit);
    let bans = if state.meets_entry_limit(unit) { terrain.three_power_entry_bans & !occupied } else { 0 };
    let airborne = state.unit_keywords(unit).has(Keywords::AIRBORNE);
    let can_go = |sq: u8| part_squares(unit.sq, unit.footprint).all(|from| {
        let to = translated_square(unit.sq, sq, from);
        if to == void {
            return true;
        }
        let part = at_anchor(unit, portion_location(from, origin, terrain));
        let region = portion_location(to, origin, terrain).region;
        bans & bit(to) == 0
            && crate::movement::blocked_border_moves(state, &part, region, terrain) & bit(to) == 0
            && (region != Region::Surface
                || !crate::catalog::site_triggers::surface_entry_blocked(state, &part, to, true, || airborne))
    });
    squares(occupied & crate::grid::adjacent_area(void, terrain.wrap))
        .filter(|&part| part != void)
        .map(|part| translated_square(part, void, unit.sq))
        .find(|&sq| sq != unit.sq
            && fits(sq, unit.footprint, terrain.wrap)
            && square_mask(unit.footprint, sq).count_ones() == occupied.count_ones()
            && can_go(sq))
        .map(|sq| portion_location(sq, origin, terrain))
}

/// The selected physical portion lands at a teleport's destination. A change
/// of region by that portion permits the rest of the unit to change regions.
pub(crate) fn teleport_footprint_to(
    state: &GameState,
    unit: &Unit,
    from: Loc,
    dest: Loc,
    rotation: Option<FootprintRotation>,
    terrain: TerrainMasks,
) -> Option<Loc> {
    let shape = unit.footprint?;
    if expands(unit) {
        return (rotation.is_none() && occupies(state, unit, from)
            && legal_placement(state, unit, dest, terrain)).then_some(dest);
    }
    let origin = Loc { sq: unit.sq, region: unit.region };
    let sq = rotation.map_or_else(
        || translated_square(from.sq, dest.sq, unit.sq),
        |turn| rotated_anchor(unit, from.sq, dest.sq, turn),
    );
    let to = portion_location(sq, dest, terrain);
    let footprint = Some(rotation.map_or(shape, |turn| shape.rotated(turn)));
    if !legal_footprint_placement(state, unit, footprint, to, terrain)
        || portion_location(dest.sq, to, terrain) != dest
    {
        return None;
    }
    if from.region == dest.region
        && !part_squares(unit.sq, unit.footprint).all(|before| {
            let after = rotation.map_or_else(
                || translated_square(unit.sq, to.sq, before),
                |turn| rotated_part(unit, to.sq, before, turn),
            );
            portion_location(before, origin, terrain).region
                == portion_location(after, to, terrain).region
        })
    {
        return None;
    }
    Some(to)
}

pub fn occupied_squares(unit: &Unit) -> u32 {
    square_mask(unit.footprint, unit.sq)
}

pub(crate) fn square_mask(footprint: Option<Footprint>, anchor: u8) -> u32 {
    if footprint.is_none() && usize::from(anchor) < NUM_SQUARES {
        return bit(anchor);
    }
    part_squares(anchor, footprint).fold(0, |area, square| area | bit(square))
}

pub(crate) fn is_void_site(state: &GameState, square: u8) -> bool {
    state
        .sites
        .get(usize::from(square))
        .and_then(Option::as_ref)
        .is_some_and(|site| {
            !site.is_rubble
                && matches!(site.card.site_overlap(), Some(crate::generated_rule_permissions::SiteOverlap::AdditionalVoid))
                && !state.site_is_silenced(square)
                && !crate::courts::site_is_disabled(state, site)
                && !state.acid_rain_at(square)
        })
}

pub(crate) fn portion_location(square: u8, anchor: Loc, terrain: TerrainMasks) -> Loc {
    let square_bit = bit(square);
    let region = portion_region(anchor.region, terrain.void & square_bit != 0, || {
        terrain.water & square_bit != 0
    });
    Loc { sq: square, region }
}

fn portion_region(anchor: Region, is_void: bool, is_water: impl FnOnce() -> bool) -> Region {
    if is_void {
        Region::Void
    } else if matches!(anchor, Region::Surface | Region::Void) {
        Region::Surface
    } else if is_water() {
        Region::Underwater
    } else {
        Region::Underground
    }
}

pub(crate) fn at_anchor(unit: &Unit, anchor: Loc) -> Unit {
    Unit {
        sq: anchor.sq,
        region: anchor.region,
        ..*unit
    }
}

pub(crate) fn expands(unit: &Unit) -> bool {
    matches!(unit.footprint, Some(Footprint::Expanding { .. })) && !unit.silenced && !unit.is_disabled()
}

/// Whether the unit moves as one of normal size when its site moves: Megamoeba, unless it can't extend and already
/// occupies several locations.
pub(crate) fn rides_site(unit: &Unit) -> bool {
    let Some(Footprint::Expanding { above, below }) = unit.footprint else { return unit.footprint.is_none() };
    let beyond = if matches!(unit.region, Region::Surface | Region::Void) { below } else { above };
    expands(unit) || ((above | below) & !bit(unit.sq) == 0 && beyond & bit(unit.sq) == 0)
}

pub(crate) fn retain_location(unit: &mut Unit, dest: Loc) {
    let Some(Footprint::Expanding { mut above, mut below }) = unit.footprint else { return };
    if expands(unit) {
        if matches!(unit.region, Region::Surface | Region::Void) {
            above |= bit(unit.sq);
        } else {
            below |= bit(unit.sq);
        }
    } else {
        let shift = |mask| squares(mask).fold(0, |m, sq| m | bit(translated_square(unit.sq, dest.sq, sq)));
        above = shift(above);
        below = shift(below);
    }
    unit.footprint = Some(Footprint::Expanding { above, below });
}

pub(crate) fn growth_power(state: &GameState, unit: &Unit) -> i16 {
    if !expands(unit) { return 0; }
    let Some(crate::generated_rule_permissions::BodyShape::Expand { void_only, power_per_location }) = unit.card.body_shape() else { return 0 };
    let count = locations(state, unit).filter(|at| !void_only || at.region == Region::Void).count();
    (count as i16).saturating_mul(power_per_location)
}

/// Auras occupy a site's surface or the void of a square without a site.
pub(crate) fn aura_location(state: &GameState, sq: u8) -> Loc {
    let region = if state.sites[usize::from(sq)].is_some() {
        Region::Surface
    } else {
        Region::Void
    };
    Loc { sq, region }
}

pub(crate) fn shares_aura_location(state: &GameState, unit: &Unit, area: u32) -> bool {
    locations(state, unit).any(|at| area & bit(at.sq) != 0 && at == aura_location(state, at.sq))
}

#[inline]
pub fn locations(state: &GameState, unit: &Unit) -> impl Iterator<Item = Loc> + use<> {
    let single = unit.footprint.is_none().then_some(Loc { sq: unit.sq, region: unit.region });
    let portions = unit.footprint.map(|_| footprint_locations(state, unit));
    single.into_iter().chain(portions.into_iter().flatten())
}

fn footprint_locations(state: &GameState, unit: &Unit) -> impl Iterator<Item = Loc> + use<> {
    let anchor = Loc {
        sq: unit.sq,
        region: unit.region,
    };
    let terrain = unit.footprint.map(|_| state.terrain_without_burrowing());
    let every = unit.footprint == Some(Footprint::EveryLocation);
    // An everywhere unit also holds each subsurface, and the void half of The Void.
    let beneath = terrain.filter(|_| every).into_iter().flat_map(|terrain| {
        squares(terrain.land)
            .map(|sq| Loc { sq, region: Region::Underground })
            .chain(squares(terrain.water).map(|sq| Loc { sq, region: Region::Underwater }))
            .chain(squares(terrain.void_overlap).map(|sq| Loc { sq, region: Region::Void }))
    });
    let growth = match unit.footprint {
        Some(Footprint::Expanding { above, below }) => Some((above, below)),
        _ => None,
    };
    let prior = growth.into_iter().flat_map(move |(above, below)| {
        let terrain = terrain.unwrap();
        squares(above).map(move |sq| portion_location(sq, Loc { sq, region: Region::Surface }, terrain))
            .chain(squares(below).map(move |sq| portion_location(sq, Loc { sq, region: Region::Underground }, terrain)))
            .filter(move |at| *at != anchor)
    });
    part_squares(anchor.sq, unit.footprint)
        .take(if growth.is_some() { 0 } else { usize::MAX })
        .map(move |square| terrain.map_or(anchor, |terrain| portion_location(square, anchor, terrain)))
        .chain(beneath)
        .chain(growth.map(|_| anchor))
        .chain(prior)
}

pub fn occupies(state: &GameState, unit: &Unit, at: Loc) -> bool {
    if unit.footprint.is_none() {
        return unit.sq == at.sq && unit.region == at.region;
    }
    locations(state, unit).any(|location| location == at)
}

pub(crate) fn units_share_location(state: &GameState, first: &Unit, second: &Unit) -> bool {
    if first.footprint.is_none() {
        return occupies(state, second, Loc { sq: first.sq, region: first.region });
    }
    if second.footprint.is_none() {
        return occupies(state, first, Loc { sq: second.sq, region: second.region });
    }
    locations(state, first).any(|at| occupies(state, second, at))
}

/// A carried unit's anchor translates with its carrier, including when only
/// a different portion of the rider overlaps the carrier's anchor.
pub(crate) fn rider_destination(
    rider: &Unit, carrier: &Unit, to: Loc, terrain: TerrainMasks,
) -> Loc {
    // An expanding rider stretches from the part that its carrier holds.
    let from = if expands(rider) {
        let shared = occupied_squares(rider) & occupied_squares(carrier);
        if shared & bit(carrier.sq) != 0 { carrier.sq } else { squares(shared).next().unwrap_or(rider.sq) }
    } else {
        rider.sq
    };
    let sq = translated_square(carrier.sq, to.sq, from);
    if rider.footprint.is_none() && carrier.footprint.is_none() {
        Loc { sq, region: to.region }
    } else {
        portion_location(sq, to, terrain)
    }
}

/// Map a shared physical portion first, then place the rider's own rotated
/// footprint around that portion. Its anchor need not touch the carrier.
pub(crate) fn rotated_rider_destination(
    rider: &Unit,
    carrier: &Unit,
    to: Loc,
    rotation: FootprintRotation,
    terrain: TerrainMasks,
) -> Option<Loc> {
    let rider_origin = Loc { sq: rider.sq, region: rider.region };
    let carrier_origin = Loc { sq: carrier.sq, region: carrier.region };
    let overlap = occupied_squares(rider) & occupied_squares(carrier);
    let shared = squares(overlap).find(|&sq| {
        portion_location(sq, rider_origin, terrain)
            == portion_location(sq, carrier_origin, terrain)
    })?;
    let portion = rotated_part(carrier, to.sq, shared, rotation);
    let anchor = rotated_anchor(rider, shared, portion, rotation);
    Some(portion_location(anchor, to, terrain))
}

/// Region overlap does not merge the surface and subsurface locations of The Void.
pub fn regions_at(state: &GameState, at: Loc) -> u8 {
    let region = 1 << at.region as u8;
    if is_void_site(state, at.sq) {
        region | (1 << Region::Void as u8)
    } else {
        region
    }
}

pub(crate) fn locations_share_region(state: &GameState, a: Loc, b: Loc) -> bool {
    regions_at(state, a) & regions_at(state, b) != 0
}

pub fn shares_region(state: &GameState, source: Loc, target: &Unit) -> bool {
    let source_regions = regions_at(state, source);
    locations(state, target).any(|at| regions_at(state, at) & source_regions != 0)
}

pub fn overlaps_area(state: &GameState, unit: &Unit, origin: Loc, area: u32) -> bool {
    let regions = regions_at(state, origin);
    locations(state, unit).any(|at| area & bit(at.sq) != 0 && regions & regions_at(state, at) != 0)
}

pub(crate) fn units_near_site(state: &GameState, sq: u8) -> impl Iterator<Item = &Unit> {
    let area = nearby_mask(sq, state.edges_connected());
    let subsurface = if state.terrain_masks().water & bit(sq) != 0 {
        Region::Underwater
    } else {
        Region::Underground
    };
    state.units.iter().filter(move |unit| {
        locations(state, unit).any(|at| {
            area & bit(at.sq) != 0 && (at.region == Region::Surface || at.region == subsurface)
        })
    })
}

pub(crate) fn in_proximity(state: &GameState, source: &Unit, target: &Unit, nearby: bool) -> bool {
    let wrap = state.edges_connected();
    locations(state, source).any(|from| {
        let area = if nearby {
            nearby_mask(from.sq, wrap)
        } else {
            adjacent_area(from.sq, wrap)
        };
        let regions = regions_at(state, from);
        locations(state, target)
            .any(|to| area & bit(to.sq) != 0 && regions & regions_at(state, to) != 0)
    })
}

pub(crate) fn banish_void_entry(state: &mut GameState, id: u16, entered: u32) -> bool {
    let Some(index) = state.unit_index(id) else {
        return false;
    };
    let unit = state.units[index];
    if unit.is_avatar
        || !squares(entered).any(|square| is_void_site(state, square))
        || state.unit_keywords(&unit).has(Keywords::VOIDWALK)
    {
        return false;
    }
    crate::effects::banish_minion(state, id, false);
    true
}

pub(crate) fn settle_void_occupants(state: &mut GameState) {
    crate::catalog::permanent_actions::banish_yog_without_voids(state);
    let mut candidates = crate::stackvec::StackVec::<u16, { crate::state::UNIT_CAPACITY }>::new();
    for unit in &state.units {
        if !unit.is_avatar
            && !(unit.death_request.is_some() && !fits(unit.sq, unit.footprint, state.edges_connected()))
            && (squares(occupied_squares(unit)).any(|square| is_void_site(state, square))
                || (unit.footprint.is_some()
                    && locations(state, unit).any(|at| at.region == Region::Void)))
        {
            candidates.push(unit.id);
        }
    }
    for &id in &candidates {
        if let Some(index) = state.unit_index(id)
            && !state
                .unit_keywords(&state.units[index])
                .has(Keywords::VOIDWALK)
        {
            crate::effects::banish_minion(state, id, false);
        }
    }
}

pub(crate) fn can_summon_at(state: &GameState, card: CardId, at: Loc) -> bool {
    let Some(footprint) = Footprint::for_entry(card) else {
        return crate::catalog::artifacts_avatars::artifact_summon_bans(state, None, card, at.region) & bit(at.sq) == 0;
    };
    let terrain = state.terrain_masks();
    if !fits(at.sq, Some(footprint), terrain.wrap) {
        return false;
    }
    let occupied = square_mask(Some(footprint), at.sq);
    let mut allowed = terrain.locations(at.region);
    let keywords = card.def().keywords;
    if (keywords.has(Keywords::VOIDWALK) || matches!(footprint, Footprint::OuterRing | Footprint::EveryLocation))
        && at.region == Region::Surface
    {
        allowed |= terrain.void;
    }
    let (entry_bans, summon_bans) = if crate::catalog::permanent_actions::card_ignores_sites(card) {
        (0, 0)
    } else {
        (terrain.three_power_entry_bans, terrain.summon_bans)
    };
    if i16::from(card.def().attack.unwrap_or(0)) >= crate::generated_rule_permissions::ENTRY_POWER {
        allowed &= !entry_bans;
    }
    occupied & (allowed & !summon_bans) == occupied
        && crate::catalog::artifacts_avatars::artifact_summon_bans(state, None, card, at.region) & occupied == 0
}

pub(crate) fn summon_anchors(
    state: &GameState,
    card: CardId,
    player: PlayerId,
    region: Region,
) -> Option<u32> {
    let footprint = Footprint::for_entry(card)?;
    let controlled = state.site_owner_mask(player);
    Some(
        (0..NUM_SQUARES as u8)
            .filter(|&sq| {
                square_mask(Some(footprint), sq) & controlled != 0
                    && can_summon_at(state, card, Loc { sq, region })
            })
            .fold(0, |mask, square| mask | bit(square)),
    )
}

pub(crate) fn footprint_reachability(
    unit: &Unit,
    terrain: TerrainMasks,
    keywords: Keywords,
    rules: crate::grid::StepRules,
    max_steps: u8,
    power_restricted: bool,
) -> [u32; 4] {
    let start = Loc {
        sq: unit.sq,
        region: unit.region,
    };
    let mut visited = [0; 4];
    visited[start.region as usize] = bit(start.sq);
    let mut frontier = visited;
    for _ in 0..max_steps {
        let mut next = [0; 4];
        for (region, anchors) in REGIONS.into_iter().zip(frontier) {
            for sq in squares(anchors) {
                let from = Loc { sq, region };
                let mut anchor_terrain = terrain;
                if power_restricted {
                    anchor_terrain.exclude_entries(square_mask(unit.footprint, sq));
                }
                let start_part = portion_location(sq, from, terrain);
                let anchor_choices = reachable_masks_with_rules(
                    anchor_terrain,
                    start_part,
                    keywords,
                    unit.is_avatar,
                    1,
                    crate::grid::StepRules { vertical_wrap: false, ..rules },
                );
                for (region, destinations) in REGIONS.into_iter().zip(anchor_choices) {
                    for destination in squares(destinations & !visited[region as usize]) {
                        let to = Loc {
                            sq: destination,
                            region,
                        };
                        if fits(to.sq, unit.footprint, terrain.wrap)
                            && part_squares(from.sq, unit.footprint)
                                .zip(part_squares(to.sq, unit.footprint))
                                .all(|(a, b)| {
                                    let before = portion_location(a, from, terrain);
                                    let after = portion_location(b, to, terrain);
                                    reachable_masks_with_rules(
                                        anchor_terrain,
                                        before,
                                        keywords,
                                        unit.is_avatar,
                                        1,
                                        crate::grid::StepRules { vertical_wrap: false, ..rules },
                                    )[after.region as usize]
                                        & bit(b)
                                        != 0
                                })
                        {
                            next[region as usize] |= bit(destination);
                        }
                    }
                }
            }
        }
        if next == [0; 4] {
            break;
        }
        for (seen, added) in visited.iter_mut().zip(next) {
            *seen |= added;
        }
        frontier = next;
    }
    visited[start.region as usize] &= !bit(start.sq);
    visited
}

pub(crate) fn crossed_edge(unit: &Unit, from: Loc, to: Loc, edge: u32) -> bool {
    from.sq != to.sq
        && part_squares(from.sq, unit.footprint)
            .zip(part_squares(to.sq, unit.footprint))
            .any(|(a, b)| bit(a) | bit(b) == edge)
}

pub(crate) fn legal_placement(
    state: &GameState,
    unit: &Unit,
    to: Loc,
    terrain: TerrainMasks,
) -> bool {
    legal_footprint_placement(state, unit, unit.footprint, to, terrain)
}

pub(crate) fn legal_footprint_placement(
    state: &GameState,
    unit: &Unit,
    footprint: Option<Footprint>,
    to: Loc,
    terrain: TerrainMasks,
) -> bool {
    if !fits(to.sq, footprint, terrain.wrap) {
        return false;
    }
    let occupied = if expands(unit) { bit(to.sq) } else { square_mask(footprint, to.sq) };
    let mut allowed = terrain.locations(to.region);
    if unit.footprint.is_some() && state.unit_keywords(unit).has(Keywords::VOIDWALK) {
        allowed |= terrain.void;
    }
    if unit.footprint.is_some() && matches!(to.region, Region::Underground | Region::Underwater) {
        let keywords = state.unit_keywords(unit);
        if keywords.has(Keywords::BURROWING) && keywords.has(Keywords::SUBMERGE) {
            allowed |= terrain.land | terrain.water;
        }
    }
    occupied & !allowed == 0
        && !crate::catalog::sites_auras::sphere_blocks_entry(state, unit, occupied)
        && (terrain.three_power_entry_bans & occupied & !occupied_squares(unit) == 0
            || !state.meets_entry_limit(unit))
}

pub(crate) fn may_force_to(state: &GameState, unit: &Unit, to: Loc, terrain: TerrainMasks) -> bool {
    if !legal_placement(state, unit, to, terrain) {
        return false;
    }
    let from = Loc {
        sq: unit.sq,
        region: unit.region,
    };
    part_squares(from.sq, unit.footprint)
        .zip(part_squares(to.sq, unit.footprint))
        .all(|(a, b)| {
            let (before, after) = if unit.footprint.is_none() {
                (from, to)
            } else {
                (
                    portion_location(a, from, terrain),
                    portion_location(b, to, terrain),
                )
            };
            let part = at_anchor(unit, before);
            if after.region == Region::Surface
                && crate::catalog::site_triggers::surface_entry_blocked(
                    state, &part, b, true, || state.unit_keywords(unit).has(Keywords::AIRBORNE),
                )
            {
                return false;
            }
            crate::movement::blocked_border_moves(state, &part, after.region, terrain) & bit(b) == 0
        })
}

pub(crate) fn may_fly_to(state: &GameState, unit: &Unit, to: Loc, terrain: TerrainMasks) -> bool {
    legal_placement(state, unit, to, terrain)
        && (unit.is_avatar
            || part_squares(unit.sq, unit.footprint)
                .zip(part_squares(to.sq, unit.footprint))
                .all(|(from, to)| terrain.air_borders.blocked_from(from, terrain.wrap) & bit(to) == 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::{query::{View, validate_world}};
    use crate::engine::{DeckSpec, create_game_in_format};
    use crate::state::{Artifact, GameFormat, Site};

    fn realm() -> GameState {
        let card = crate::cards::card_by_name("Sorcerer").unwrap();
        let deck = || DeckSpec { avatar: card, atlas: vec![], spellbook: vec![], collection: vec![] };
        let mut world = create_game_in_format(
            [deck(), deck()], 0, 0, GameFormat::Constructed,
        );
        let valley = crate::cards::card_by_name("Valley").unwrap();
        for (sq, site) in world.sites.iter_mut().enumerate() {
            *site = Some(Site::played(valley, 0, sq as u8));
        }
        world.units[0].sq = 12;
        world
    }

    #[test]
    fn dynamic_avatar_uses_every_board_location_and_preserves_standard_shapes() {
        let mut world = realm();
        let mut avatar = world.units[0];
        assert!(stretched(&avatar, 0, false).is_none());
        while occupied_squares(&avatar) != crate::grid::ALL_SQUARES_MASK {
            let (sq, footprint) = (0..NUM_SQUARES as u8)
                .find_map(|sq| stretched(&avatar, sq, false).map(|shape| (sq, shape)))
                .expect("a proper connected subset of the realm has an adjacent square");
            let old = occupied_squares(&avatar);
            avatar.footprint = Some(footprint);
            assert_eq!(occupied_squares(&avatar), old | bit(sq));
        }
        world.units[0] = avatar;
        assert_eq!(locations(&world, &avatar).count(), NUM_SQUARES);
        assert!(fits(avatar.sq, avatar.footprint, false));
        assert!(!fits(avatar.sq, avatar.footprint.map(|shape| shape.rotated(FootprintRotation::Clockwise)), true));
        assert!(validate_world(View::new(&world)).is_ok());
        #[cfg(feature = "ecs-replay")]
        assert!(serde_json::to_value(avatar.footprint).unwrap()["Dynamic"].is_array());
        assert_eq!(square_mask(Some(Footprint::TwoByTwo), 6), bit(6) | bit(7) | bit(11) | bit(12));
        #[cfg(feature = "ecs-replay")]
        assert_eq!(serde_json::to_value(Footprint::TwoByTwo).unwrap(), "TwoByTwo");
    }

    #[test]
    fn asymmetric_avatar_teleports_around_its_chosen_part_and_carries_its_artifact() {
        let mut world = realm();
        for sq in [11, 6] {
            world.units[0].footprint = stretched(&world.units[0], sq, false);
        }
        let avatar = world.units[0];
        let artifact = world.alloc_id();
        world.artifacts.push(Artifact {
            id: artifact, card: crate::cards::card_by_name("Bull Whip").unwrap(),
            owner: 0, controller: 0, sq: 11, region: Region::Surface,
            carried_by: Some(avatar.id), tapped: false, facing: 0,
        });
        let surface = |sq| Loc { sq, region: Region::Surface };
        let rotation = FootprintRotation::Clockwise;
        let anchor = rotated_teleport_anchor(
            &world, &avatar, surface(6), surface(13), rotation, world.terrain_masks(),
        ).unwrap();
        assert_eq!(anchor, surface(9));
        super::super::relocate::teleport_rotated_unit(&mut world, 0, anchor, rotation).unwrap();
        assert_eq!(occupied_squares(&world.units[0]), bit(9) | bit(13) | bit(14));
        assert_eq!((world.artifacts[0].sq, world.artifacts[0].carried_by), (14, Some(avatar.id)));
        assert!(validate_world(View::new(&world)).is_ok());
    }
}
