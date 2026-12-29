//! 4x5 Sorcery realm represented as a 20-bit u32 bitboard with compile-time adjacency LUTs
//! (both standard planar and Magellan Globe torus-wrapped) plus zero-allocation region-aware BFS.

use crate::cards::Keywords;

pub const GRID_W: usize = 5;
pub const GRID_H: usize = 4;
pub const NUM_SQUARES: usize = GRID_W * GRID_H; // 20
pub const ALL_SQUARES_MASK: u32 = (1 << NUM_SQUARES) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub enum CardinalDirection {
    East,
    West,
    North,
    South,
}

impl CardinalDirection {
    pub const ALL: [Self; 4] = [Self::East, Self::West, Self::North, Self::South];

    fn offset(self) -> (isize, isize) {
        match self {
            Self::East => (1, 0),
            Self::West => (-1, 0),
            Self::North => (0, 1),
            Self::South => (0, -1),
        }
    }

    pub(crate) fn step(self, sq: u8, distance: isize) -> Option<u8> {
        let (x, y) = xy_of(sq);
        let (dx, dy) = self.offset();
        let x = x.checked_add_signed(dx * distance)?;
        let y = y.checked_add_signed(dy * distance)?;
        (x < GRID_W && y < GRID_H).then(|| sq_of(x, y))
    }

    /// Find the square in this direction, wrapping when the realm's edges are connected.
    pub fn adjacent(self, sq: u8, wrap: bool) -> Option<u8> {
        self.adjacent_vwrap(sq, wrap, false)
    }

    /// Find the square in this direction, supporting full torus wrap or vertical-only wrap.
    pub fn adjacent_vwrap(self, sq: u8, wrap: bool, vwrap: bool) -> Option<u8> {
        if !wrap && !vwrap {
            return self.step(sq, 1);
        }
        let (x, y) = xy_of(sq);
        let (dx, dy) = self.offset();
        let nx = if wrap {
            (x as isize + dx).rem_euclid(GRID_W as isize) as usize
        } else {
            let nx = x.checked_add_signed(dx)?;
            if nx >= GRID_W {
                return None;
            }
            nx
        };
        let ny = (y as isize + dy).rem_euclid(GRID_H as isize) as usize;
        Some(sq_of(nx, ny))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub enum Region {
    Surface = 0,
    Underground = 1,
    Underwater = 2,
    Void = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize, serde::Deserialize))]
pub struct Loc {
    pub sq: u8,
    pub region: Region,
}

#[inline(always)]
pub const fn sq_of(x: usize, y: usize) -> u8 {
    (y * GRID_W + x) as u8
}

#[inline(always)]
pub const fn xy_of(sq: u8) -> (usize, usize) {
    ((sq as usize) % GRID_W, (sq as usize) / GRID_W)
}

#[inline(always)]
pub const fn bit(sq: u8) -> u32 {
    1u32 << sq
}

#[inline(always)]
pub const fn chebyshev(a: u8, b: u8) -> u8 {
    let (ax, ay) = xy_of(a);
    let (bx, by) = xy_of(b);
    let dx = ax.abs_diff(bx);
    let dy = ay.abs_diff(by);
    (if dx > dy { dx } else { dy }) as u8
}

#[inline(always)]
pub const fn manhattan(a: u8, b: u8) -> u8 {
    let (ax, ay) = xy_of(a);
    let (bx, by) = xy_of(b);
    (ax.abs_diff(bx) + ay.abs_diff(by)) as u8
}

/// Steps between squares, using the shorter way round when the edges are connected.
pub const fn steps_between(a: u8, b: u8, wrap: bool) -> usize {
    let (ax, ay) = xy_of(a);
    let (bx, by) = xy_of(b);
    let (dx, dy) = (ax.abs_diff(bx), ay.abs_diff(by));
    if !wrap {
        return dx + dy;
    }
    (if GRID_W - dx < dx { GRID_W - dx } else { dx }) + if GRID_H - dy < dy { GRID_H - dy } else { dy }
}

const fn build_adj(diag: bool, wrap: bool, vwrap: bool) -> [u32; NUM_SQUARES] {
    let mut table = [0u32; NUM_SQUARES];
    let mut sq = 0;
    while sq < NUM_SQUARES {
        let x = (sq % GRID_W) as isize;
        let y = (sq / GRID_W) as isize;
        let mut mask = 0u32;
        let mut dy: isize = -1;
        while dy <= 1 {
            let mut dx: isize = -1;
            while dx <= 1 {
                if dx != 0 || dy != 0 {
                    let is_diag = dx != 0 && dy != 0;
                    if diag || !is_diag {
                        let nx = x + dx;
                        let ny = y + dy;
                        let in_x = wrap || (nx >= 0 && nx < GRID_W as isize);
                        let in_y = wrap || vwrap || (ny >= 0 && ny < GRID_H as isize);
                        if in_x && in_y {
                            let wx = nx.rem_euclid(GRID_W as isize) as usize;
                            let wy = ny.rem_euclid(GRID_H as isize) as usize;
                            mask |= 1u32 << (wy * GRID_W + wx);
                        }
                    }
                }
                dx += 1;
            }
            dy += 1;
        }
        table[sq] = mask;
        sq += 1;
    }
    table
}

/// Orthogonal 4-neighbours (planar)
pub static ORTH_ADJ: [u32; NUM_SQUARES] = build_adj(false, false, false);
/// Orthogonal 4-neighbours (Magellan Globe torus-wrapped)
pub static ORTH_ADJ_WRAP: [u32; NUM_SQUARES] = build_adj(false, true, false);
/// Orthogonal 4-neighbours (top-bottom vertical-wrapped)
pub static ORTH_ADJ_VWRAP: [u32; NUM_SQUARES] = build_adj(false, false, true);
/// 8-neighbours (planar — Airborne diagonal steps & "nearby" excluding self)
pub static DIAG_ADJ: [u32; NUM_SQUARES] = build_adj(true, false, false);
/// 8-neighbours (Magellan Globe torus-wrapped)
pub static DIAG_ADJ_WRAP: [u32; NUM_SQUARES] = build_adj(true, true, false);
/// 8-neighbours (top-bottom vertical-wrapped)
pub static DIAG_ADJ_VWRAP: [u32; NUM_SQUARES] = build_adj(true, false, true);

/// Orthogonal neighbours only. Use for steps, borders and "other adjacent squares".
/// For the rules term "adjacent", use [`adjacent_area`].
#[inline(always)]
pub fn adjacent_mask(sq: u8, wrap: bool) -> u32 {
    if wrap { ORTH_ADJ_WRAP[sq as usize] } else { ORTH_ADJ[sq as usize] }
}

/// An adjacent square is the origin or an orthogonal neighbour. Excluding
/// another unit by identity must not exclude other units occupying the origin.
#[inline(always)]
pub fn adjacent_area(sq: u8, wrap: bool) -> u32 {
    adjacent_mask(sq, wrap) | bit(sq)
}

/// The origin plus orthogonal and diagonal neighbours.
#[inline(always)]
pub fn nearby_mask(sq: u8, wrap: bool) -> u32 {
    let adj = if wrap { DIAG_ADJ_WRAP[sq as usize] } else { DIAG_ADJ[sq as usize] };
    adj | bit(sq)
}

/// A square and the side of that square where a border is placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize, serde::Deserialize))]
pub struct Border {
    pub square: u8,
    pub direction: CardinalDirection,
}

impl Border {
    pub(crate) fn squares(self, wrap: bool) -> Option<u32> {
        if self.square as usize >= NUM_SQUARES {
            return None;
        }
        let neighbor = self.direction.adjacent(self.square, wrap)?;
        Some(bit(self.square) | bit(neighbor))
    }
}

/// Undirected borders, stored at the south or west end of each edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BorderMask {
    north: u32,
    east: u32,
}

impl BorderMask {
    pub(crate) fn is_empty(self) -> bool {
        self.north | self.east == 0
    }

    fn union(self, other: Self) -> Self {
        Self {
            north: self.north | other.north,
            east: self.east | other.east,
        }
    }

    pub(crate) fn block(&mut self, square: u8, direction: CardinalDirection, wrap: bool) {
        use CardinalDirection::{East, North, South, West};
        let Some(neighbor) = direction.adjacent(square, wrap) else {
            return;
        };
        match direction {
            North => self.north |= bit(square),
            South => self.north |= bit(neighbor),
            East => self.east |= bit(square),
            West => self.east |= bit(neighbor),
        }
    }

    pub(crate) fn blocked_from(self, square: u8, wrap: bool) -> u32 {
        use CardinalDirection::{East, North, South, West};
        let blocked_axis = |edges, forward: CardinalDirection, back: CardinalDirection| {
            if edges == 0 {
                return 0;
            }
            let forward = if edges & bit(square) != 0 {
                forward.adjacent(square, wrap).map_or(0, bit)
            } else {
                0
            };
            forward | (back.adjacent(square, wrap).map_or(0, bit) & edges)
        };
        blocked_axis(self.north, North, South) | blocked_axis(self.east, East, West)
    }
}

/// Bitboard terrain snapshot for zero-allocation region-aware BFS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerrainMasks {
    pub land: u32,
    pub water: u32,
    pub void: u32,
    pub void_overlap: u32,
    pub three_power_entry_bans: u32,
    pub summon_bans: u32,
    pub ground_borders: BorderMask,
    pub air_borders: BorderMask,
    pub all_minions_burrow: bool,
    pub wrap: bool,
}

impl TerrainMasks {
    pub(crate) fn locations(self, region: Region) -> u32 {
        match region {
            Region::Surface => self.land | self.water,
            Region::Underground => self.land,
            Region::Underwater => self.water,
            Region::Void => self.void,
        }
    }

    pub(crate) fn exclude_entries(&mut self, occupied: u32) {
        let blocked = self.three_power_entry_bans & !occupied;
        self.land &= !blocked;
        self.water &= !blocked;
        self.void_overlap &= !blocked;
    }


    pub(crate) fn crossing_borders(
        self,
        airborne: bool,
        is_avatar: bool,
        low_power: bool,
    ) -> (BorderMask, BorderMask) {
        let air = if !is_avatar && (airborne || low_power) {
            self.air_borders
        } else {
            BorderMask::default()
        };
        let surface = if airborne { air } else { self.ground_borders.union(air) };
        (surface, air)
    }
}

/// Zero-allocation region-aware reachability BFS.
/// Returns 4 bitmasks `[surface, underground, underwater, void]` of all locations reachable
/// in `1..=max_steps` legal steps (respecting Airborne diagonals, ground borders,
/// Burrowing, Submerge, Voidwalk, vertical transitions, and Magellan Globe wraps).
/// Use `GameState::reachable_by` to apply restrictions that depend on effective power.
pub fn reachable_masks(
    terrain: TerrainMasks,
    start: Loc,
    kw: Keywords,
    is_avatar: bool,
    max_steps: u8,
) -> [u32; 4] {
    reachable_masks_with_rules(terrain, start, kw, is_avatar, max_steps, StepRules::default())
}

#[derive(Clone, Copy, Default)]
pub(crate) struct StepRules {
    pub low_power: bool,
    pub vertical_wrap: bool,
    pub blocked_water_transitions: u32,
}

pub(crate) fn reachable_masks_with_rules(
    terrain: TerrainMasks,
    start: Loc,
    kw: Keywords,
    is_avatar: bool,
    max_steps: u8,
    rules: StepRules,
) -> [u32; 4] {
    let StepRules { low_power, vertical_wrap: vwrap, blocked_water_transitions } = rules;
    if max_steps == 0 || kw.has(Keywords::IMMOBILE) {
        return [0; 4];
    }
    let airborne = kw.has(Keywords::AIRBORNE);
    let (surface_borders, air_borders) = terrain.crossing_borders(airborne, is_avatar, low_power);
    let check_surface_borders = !surface_borders.is_empty();
    let check_air_borders = !air_borders.is_empty();
    let burrowing = kw.has(Keywords::BURROWING) && !is_avatar;
    let submerge = kw.has(Keywords::SUBMERGE) && !is_avatar;
    let voidwalk = kw.has(Keywords::VOIDWALK) && !is_avatar;

    let mut visited = [0u32; 4];
    let mut frontier = [0u32; 4];
    visited[start.region as usize] |= bit(start.sq);
    frontier[start.region as usize] |= bit(start.sq);

    let sited = terrain.land | terrain.water;

    for _ in 0..max_steps {
        let mut next = [0u32; 4];

        // 1. From SURFACE
        let mut f = frontier[Region::Surface as usize];
        while f != 0 {
            let sq = f.trailing_zeros() as usize;
            f &= f - 1;
            let b = 1u32 << sq;
            let adj = if airborne {
                if terrain.wrap { DIAG_ADJ_WRAP[sq] } else if vwrap { DIAG_ADJ_VWRAP[sq] } else { DIAG_ADJ[sq] }
            } else if terrain.wrap {
                ORTH_ADJ_WRAP[sq]
            } else if vwrap {
                ORTH_ADJ_VWRAP[sq]
            } else {
                ORTH_ADJ[sq]
            };
            let blocked = if check_surface_borders {
                surface_borders.blocked_from(sq as u8, terrain.wrap)
            } else {
                0
            };
            next[Region::Surface as usize] |= adj & sited & !blocked;
            if voidwalk {
                let blocked = if check_air_borders {
                    air_borders.blocked_from(sq as u8, terrain.wrap)
                } else {
                    0
                };
                next[Region::Void as usize] |= adj & terrain.void & !blocked;
                let overlap = adj & terrain.void_overlap;
                if burrowing {
                    next[Region::Underground as usize] |= overlap & terrain.land;
                }
                if submerge {
                    next[Region::Underwater as usize] |= overlap & terrain.water;
                }
            }
            // In-place vertical dive
            if burrowing && (b & terrain.land) != 0 {
                next[Region::Underground as usize] |= b;
            }
            if submerge && b & terrain.water & !blocked_water_transitions != 0 {
                next[Region::Underwater as usize] |= b;
            }
        }

        // Subsurface movement shares adjacency and void transitions. The
        // starting region controls lateral movement and access to the surface.
        for (region, lateral, blocked) in [
            (Region::Underground, burrowing, 0),
            (Region::Underwater, submerge, blocked_water_transitions),
        ] {
            let mut f = frontier[region as usize];
            while f != 0 {
                let sq = f.trailing_zeros() as usize;
                f &= f - 1;
                let b = 1u32 << sq;
                let adj = if terrain.wrap { ORTH_ADJ_WRAP[sq] } else if vwrap { ORTH_ADJ_VWRAP[sq] } else { ORTH_ADJ[sq] };
                if lateral && burrowing {
                    next[Region::Underground as usize] |= adj & terrain.land;
                }
                if lateral && submerge {
                    next[Region::Underwater as usize] |= adj & terrain.water;
                }
                if voidwalk {
                    next[Region::Void as usize] |= adj & terrain.void;
                    let overlap = adj & terrain.void_overlap;
                    next[Region::Surface as usize] |= overlap;
                    if burrowing {
                        next[Region::Underground as usize] |= overlap & terrain.land;
                    }
                    if submerge {
                        next[Region::Underwater as usize] |= overlap & terrain.water;
                    }
                }
                next[Region::Surface as usize] |= b & sited & !blocked;
            }
        }

        // 4. From VOID
        let mut f = frontier[Region::Void as usize];
        if voidwalk {
            // Each actual location on The Void is also part of the void region.
            f |= terrain.void_overlap & (frontier[0] | frontier[1] | frontier[2]);
        }
        while f != 0 {
            let sq = f.trailing_zeros() as usize;
            f &= f - 1;
            let adj = if terrain.wrap { ORTH_ADJ_WRAP[sq] } else if vwrap { ORTH_ADJ_VWRAP[sq] } else { ORTH_ADJ[sq] };
            if voidwalk {
                let above_ground = if check_air_borders {
                    adj & !air_borders.blocked_from(sq as u8, terrain.wrap)
                } else {
                    adj
                };
                next[Region::Void as usize] |= above_ground & terrain.void;
                let surface_blocked = if (frontier[Region::Surface as usize] & (1 << sq) != 0)
                    && ((frontier[1] | frontier[2] | frontier[3]) & (1 << sq) == 0)
                {
                    surface_borders.blocked_from(sq as u8, terrain.wrap)
                } else {
                    0
                };
                next[Region::Surface as usize] |= above_ground & sited & !surface_blocked;
                if burrowing {
                    next[Region::Underground as usize] |= adj & terrain.land;
                }
                if submerge {
                    next[Region::Underwater as usize] |= adj & terrain.water;
                }
            }
        }

        let mut any = 0u32;
        for r in 0..4 {
            next[r] &= !visited[r];
            visited[r] |= next[r];
            frontier[r] = next[r];
            any |= next[r];
        }
        if any == 0 {
            break;
        }
    }

    // Exclude starting location itself
    visited[start.region as usize] &= !bit(start.sq);
    visited
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_area_includes_here_without_adding_a_zero_length_step() {
        for wrap in [false, true] {
            for from in 0..NUM_SQUARES as u8 {
                let (x, y) = xy_of(from);
                for to in 0..NUM_SQUARES as u8 {
                    let (tx, ty) = xy_of(to);
                    let dx = x.abs_diff(tx);
                    let dy = y.abs_diff(ty);
                    let dx = if wrap { dx.min(GRID_W - dx) } else { dx };
                    let dy = if wrap { dy.min(GRID_H - dy) } else { dy };
                    assert_eq!(adjacent_mask(from, wrap) & bit(to) != 0, dx + dy == 1);
                    assert_eq!(adjacent_area(from, wrap) & bit(to) != 0, dx + dy <= 1);
                    assert_eq!(nearby_mask(from, wrap) & bit(to) != 0, dx.max(dy) <= 1);
                }
            }
        }
    }

    #[test]
    fn ground_borders_are_undirected_in_bounded_and_connected_realms() {
        for wrap in [false, true] {
            for square in 0..NUM_SQUARES as u8 {
                for direction in CardinalDirection::ALL {
                    let mut borders = BorderMask::default();
                    borders.block(square, direction, wrap);
                    if let Some(neighbor) = direction.adjacent(square, wrap) {
                        assert_eq!(borders.blocked_from(square, wrap), bit(neighbor));
                        assert_eq!(borders.blocked_from(neighbor, wrap), bit(square));
                    } else {
                        assert!(borders.is_empty());
                    }
                }
            }
        }
    }
}
