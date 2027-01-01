pub(crate) mod economic;
use crate::{s, sim_math::*};
use std::hash::{Hash, Hasher};
use std::{cmp::Reverse, collections::BinaryHeap};

use crate::{game::CrowdParams, grid::Grid};

pub const TILE_SIZE: SimScalar = s!(8.0);

/// Unit weights in a crowd load are in `1 / LOAD_SCALE` units
pub const LOAD_SCALE: u32 = 16;

/// Path costs are in tenths of a tile
const WALL_COST: u32 = 6;
const PULL_SLACK: u32 = 12;

pub(crate) const NEIGHBORS: [(TileVec2, u32); 8] = [
    (ivec2(1, 0), 10),
    (ivec2(-1, 0), 10),
    (ivec2(0, 1), 10),
    (ivec2(0, -1), 10),
    (ivec2(1, 1), 14),
    (ivec2(-1, 1), 14),
    (ivec2(1, -1), 14),
    (ivec2(-1, -1), 14),
];

#[repr(u8)]
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    #[default]
    Open,
    Mountain,
    Rocky,
    Pond,
    Water,
}

impl Tile {
    #[allow(non_upper_case_globals)]
    pub const Wall: Self = Self::Mountain;
    pub fn pathable(self) -> bool {
        matches!(self, Self::Open | Self::Pond)
    }
    pub fn blocks_shots(self) -> bool {
        matches!(self, Self::Mountain | Self::Rocky)
    }
    pub fn cost_multiplier(self) -> u32 {
        if self == Self::Pond { 10 } else { 1 }
    }
}

#[derive(Clone)]
pub struct Map {
    pub tiles: Grid<Tile>,
}

impl Map {
    pub fn new(size: SimVec2) -> Self {
        assert!(size.in_world_range() && size.x > s!(0) && size.y > s!(0));
        Self {
            tiles: Grid::new(grid_dimensions(size, TILE_SIZE), TILE_SIZE),
        }
    }

    pub fn is_open(&self, tile: TileVec2) -> bool {
        self.tiles.get(tile).is_some_and(|t| t.pathable())
    }

    pub fn is_wall(&self, tile: TileVec2) -> bool {
        self.tiles.get(tile).is_some_and(|t| !t.pathable())
    }

    /// Returns true if the tile changed
    pub fn set(&mut self, position: SimVec2, tile: Tile) -> bool {
        match self.tiles.get_mut(self.tiles.position_to_tile(position)) {
            Some(t) if *t != tile => {
                *t = tile;
                true
            }
            _ => false,
        }
    }

    pub fn fill_rect(&mut self, min: SimVec2, max: SimVec2, tile: Tile) {
        let a = self.tiles.position_to_tile(min);
        let b = self.tiles.position_to_tile(max - SimVec2::splat(s!(0.001)));

        for y in a.y..=b.y {
            for x in a.x..=b.x {
                if let Some(t) = self.tiles.get_mut(ivec2(x, y)) {
                    *t = tile;
                }
            }
        }
    }

    /// Diagonal steps are not allowed to cut wall corners
    pub(crate) fn can_step(&self, from: TileVec2, d: TileVec2) -> bool {
        self.is_open(from)
            && self.is_open(from + d)
            && (d.x == 0
                || d.y == 0
                || (self.is_open(from + ivec2(d.x, 0)) && self.is_open(from + ivec2(0, d.y))))
    }

    /// Walks every tile the segment crosses. False on a wall, or once the
    /// penalties after the first tile add up to more than `budget`
    fn clear_line(&self, a: SimVec2, b: SimVec2, penalty: &[u32], budget: u32, shot: bool) -> bool {
        // Compare exact rational crossing times instead of using reciprocal
        // floats (which relied on infinity for horizontal/vertical rays).
        let clear = |t| {
            if shot {
                self.tiles.get(t).is_some_and(|v| !v.blocks_shots())
            } else {
                self.is_open(t)
            }
        };
        let mut tile = self.tiles.position_to_tile(a);
        let end = self.tiles.position_to_tile(b);
        let (ax, ay) = (i128::from(a.x.to_bits()), i128::from(a.y.to_bits()));
        let dx = i128::from(b.x.to_bits()) - ax;
        let dy = i128::from(b.y.to_bits()) - ay;
        let sx = dx.signum() as i32;
        let sy = dy.signum() as i32;
        let stride = i128::from(TILE_SIZE.to_bits());
        let mut tx = ((i128::from(tile.x) + i128::from(sx > 0)) * stride - ax).abs();
        let mut ty = ((i128::from(tile.y) + i128::from(sy > 0)) * stride - ay).abs();
        let mut spent = 0u32;
        while tile != end {
            if !clear(tile) {
                return false;
            }
            // Equal crossing times retain the old y-before-x tie break.
            if tile.y == end.y || (tile.x != end.x && tx * dy.abs() < ty * dx.abs()) {
                tile.x += sx;
                tx += stride;
            } else {
                tile.y += sy;
                ty += stride;
            }
            let Some(i) = self.tiles.tile_to_index(tile) else {
                return false;
            };
            spent = spent
                .checked_add(penalty.get(i).copied().unwrap_or(0))
                .expect("ray cost overflow");
            if spent > budget {
                return false;
            }
        }

        clear(end)
    }

    /// Whether no wall lies on the straight line between two points
    pub fn can_see(&self, a: SimVec2, b: SimVec2) -> bool {
        self.clear_line(a, b, &[], 0, false)
    }

    pub fn can_shoot(&self, a: SimVec2, b: SimVec2) -> bool {
        self.clear_line(a, b, &[], 0, true)
    }

    pub(crate) fn crosses_pond(&self, a: SimVec2, b: SimVec2) -> bool {
        let delta = b - a;
        let steps = ((delta.length() / (TILE_SIZE / s!(2))).to_num::<u32>()).max(1);
        (0..=steps).any(|i| {
            self.tiles.get(self.tiles.position_to_tile(
                a + delta * (SimScalar::strict_from_num(i) / SimScalar::strict_from_num(steps)),
            )) == Some(&Tile::Pond)
        })
    }

    /// Extra cost of each tile, from the crowd around it and from nearby walls
    fn penalties(&self, load: &[u32], params: &CrowdParams) -> Vec<u32> {
        (0..self.tiles.get_tile_count())
            .map(|i| {
                let tile = self.tiles.index_to_tile(i);
                let mut crowd = load[i];
                let mut wall = 0;

                for (d, _) in NEIGHBORS {
                    let Some(n) = self.tiles.tile_to_index(tile + d) else {
                        continue;
                    };
                    crowd = crowd.saturating_add(load[n]);
                    if !self.tiles[n].pathable() {
                        wall = WALL_COST;
                    }
                }

                (crowd.saturating_mul(params.cost) / (9 * LOAD_SCALE)).min(params.max_cost)
                    + wall
                    + 10 * (self.tiles[i].cost_multiplier() - 1)
            })
            .collect()
    }

    /// Whether a circle of `radius` can go straight from `a` to `b`
    pub fn can_pass(&self, a: SimVec2, b: SimVec2, radius: SimScalar) -> bool {
        // a hair narrower, so circles touching a wall or the border still pass
        let side = (b - a).normalize_or_zero().perp() * (radius - s!(0.01)).max(s!(0));
        self.can_see(a, b) && self.can_see(a + side, b + side) && self.can_see(a - side, b - side)
    }

    /// `position`, or the centre of the closest open tile if it is not on one
    pub fn nearest_open(&self, position: SimVec2) -> SimVec2 {
        if self.is_open(self.tiles.position_to_tile(position)) {
            return position;
        }

        let half = SimVec2::splat(TILE_SIZE / s!(2.0));
        (0..self.tiles.get_tile_count())
            .filter(|&i| self.tiles[i].pathable())
            .map(|i| self.tiles.index_to_position(i) + half)
            .min_by(|a, b| {
                a.distance_squared(position)
                    .cmp(&b.distance_squared(position))
            })
            .unwrap_or(position)
    }

    /// Which tiles can be walked to from `start`, by tile index
    pub fn reachable(&self, start: TileVec2) -> Vec<bool> {
        let mut seen = vec![false; self.tiles.get_tile_count()];
        let mut queue = Vec::new();
        if let Some(i) = self
            .tiles
            .tile_to_index(start)
            .filter(|_| self.is_open(start))
        {
            seen[i] = true;
            queue.push(start);
        }

        // breadth first, with the list of visited tiles as the queue
        let mut head = 0;
        while let Some(&tile) = queue.get(head) {
            head += 1;
            for (d, _) in NEIGHBORS {
                if !self.can_step(tile, d) {
                    continue;
                }
                if let Some(n) = self.tiles.tile_to_index(tile + d)
                    && !seen[n]
                {
                    seen[n] = true;
                    queue.push(tile + d);
                }
            }
        }

        seen
    }

    /// Returns the position of a circle after pushing it out of walls
    pub fn collide(&self, mut pos: SimVec2, radius: SimScalar) -> SimVec2 {
        let center = self.tiles.position_to_tile(pos);

        // center inside a wall: leave through the closest open side
        if self.is_wall(center) {
            let min = self.tiles.tile_to_position(center);
            let max = min + SimVec2::splat(TILE_SIZE);

            let exit = [
                (ivec2(-1, 0), vec2(min.x - radius, pos.y)),
                (ivec2(1, 0), vec2(max.x + radius, pos.y)),
                (ivec2(0, -1), vec2(pos.x, min.y - radius)),
                (ivec2(0, 1), vec2(pos.x, max.y + radius)),
            ]
            .into_iter()
            .filter(|&(d, _)| self.is_open(center + d))
            .map(|(_, p)| p)
            .min_by(|a, b| a.distance_squared(pos).cmp(&b.distance_squared(pos)));

            return exit.unwrap_or(pos);
        }

        let a = self.tiles.position_to_tile(pos - SimVec2::splat(radius));
        let b = self.tiles.position_to_tile(pos + SimVec2::splat(radius));

        for y in a.y..=b.y {
            for x in a.x..=b.x {
                if !self.is_wall(ivec2(x, y)) {
                    continue;
                }

                let min = self.tiles.tile_to_position(ivec2(x, y));
                let closest = pos.clamp(min, min + SimVec2::splat(TILE_SIZE));
                let delta = pos - closest;
                let distance = delta.length();

                if distance > s!(0.0) && distance < radius {
                    pos = closest + (delta / distance) * radius;
                }
            }
        }

        pos
    }
}

impl Map {
    pub(crate) fn hash_state(&self, hash: &mut impl Hasher) {
        let size = self.tiles.get_size();
        size.x.hash(hash);
        size.y.hash(hash);
        self.tiles.get_tile_size().to_bits().hash(hash);
        for tile in &self.tiles {
            (*tile as u8).hash(hash);
        }
    }
}

/// Waypoints towards a single goal, shared by every unit heading there
pub struct FlowField {
    goal: SimVec2,
    targets: Grid<Option<SimVec2>>,
}

impl FlowField {
    /// `load` is the weight of the units on each tile, scaled by `LOAD_SCALE`
    pub fn new(map: &Map, goal: SimVec2, load: &[u32]) -> Self {
        Self::with_crowd(map, goal, load, &CrowdParams::default())
    }

    /// Like `new`, with non-default crowd costs
    pub fn with_crowd(map: &Map, goal: SimVec2, load: &[u32], crowd: &CrowdParams) -> Self {
        Self::with_crowd_clearance(map, goal, load, crowd, s!(0))
    }

    /// Larger units retain safe clearances when pulling shortcuts.
    pub(crate) fn with_crowd_clearance(
        map: &Map,
        goal: SimVec2,
        load: &[u32],
        crowd: &CrowdParams,
        radius: SimScalar,
    ) -> Self {
        assert!(goal.in_world_range(), "goal outside supported world range");
        let count = map.tiles.get_tile_count();
        assert_eq!(load.len(), count);
        let mut targets: Grid<Option<SimVec2>> = Grid::new(map.tiles.get_size(), TILE_SIZE);

        // a goal inside a wall or off the map moves to the closest open tile
        let goal = map.nearest_open(goal);

        let penalty = map.penalties(load, crowd);
        let half = SimVec2::splat(TILE_SIZE / s!(2.0));

        // Dijkstra outwards from the goal
        let mut cost = vec![u32::MAX; count];
        let mut next = vec![usize::MAX; count];
        // penalties collected on the way from a tile to the goal
        let mut crowding = vec![0u32; count];
        let mut queue = BinaryHeap::new();

        if let Some(start) = map.tiles.position_to_index(goal) {
            cost[start] = 0;
            targets[start] = Some(goal);
            queue.push(Reverse((0, start)));
        }

        while let Some(Reverse((c, i))) = queue.pop() {
            if c > cost[i] {
                continue;
            }

            // string pull: skip ahead to the next tile's waypoint if it is visible.
            // Tiles pop in cost order, so that waypoint is already final
            if next[i] != usize::MAX {
                let parent = next[i];
                crowding[i] = crowding[parent]
                    .checked_add(penalty[parent])
                    .expect("crowding overflow");

                let center = map.tiles.index_to_position(i) + half;
                let pulled = targets[parent].filter(|&target| {
                    let Some(t) = map.tiles.position_to_index(target) else {
                        return false;
                    };
                    let budget = crowding[i]
                        .checked_sub(crowding[t])
                        .and_then(|v| v.checked_add(PULL_SLACK))
                        .expect("invalid pull budget");
                    // two parallel rays, so units do not get steered into corners
                    let side = (target - center).normalize_or_zero().perp() * (TILE_SIZE * s!(0.4));

                    (radius <= s!(1.6) || map.can_pass(center, target, radius))
                        && map.clear_line(center + side, target, &penalty, budget, false)
                        && map.clear_line(center - side, target, &penalty, budget, false)
                });

                targets[i] = pulled.or(Some(map.tiles.index_to_position(parent) + half));
            }

            let tile = map.tiles.index_to_tile(i);
            for (d, step) in NEIGHBORS {
                if !map.can_step(tile, d) {
                    continue;
                }

                let Some(n) = map.tiles.tile_to_index(tile + d) else {
                    continue;
                };
                let total = c
                    .checked_add(step + (step - 10) * (map.tiles[i].cost_multiplier() - 1))
                    .and_then(|v| v.checked_add(penalty[i]))
                    .expect("path cost overflow");
                if total < cost[n] {
                    cost[n] = total;
                    next[n] = i;
                    queue.push(Reverse((total, n)));
                }
            }
        }

        Self { goal, targets }
    }

    /// Whether `position` is within `radius` of the goal with no wall in between
    pub fn reached(&self, map: &Map, position: SimVec2, radius: SimScalar) -> bool {
        position.distance_squared(self.goal) <= radius.strict_mul(radius)
            && map.can_see(position, self.goal)
    }

    /// Unit vector towards the waypoint, `None` where the field has no path
    pub fn direction(&self, position: SimVec2) -> Option<SimVec2> {
        let target = (*self.targets.get(self.targets.position_to_tile(position))?)?;
        Some((target - position).normalize_or_zero())
    }

    /// Desired movement, length 0..=1. Slows down within `arrival_radius` of a visible goal
    pub fn steer(&self, position: SimVec2, arrival_radius: SimScalar) -> SimVec2 {
        let Some(&Some(target)) = self
            .targets
            .position_to_index(position)
            .map(|i| &self.targets[i])
        else {
            return SimVec2::ZERO;
        };

        if target == self.goal {
            ((target - position) / arrival_radius).clamp_length_max(s!(1.0))
        } else {
            (target - position).normalize_or_zero()
        }
    }

    pub(crate) fn hash_state(&self, hash: &mut impl Hasher) {
        self.goal.x.to_bits().hash(hash);
        self.goal.y.to_bits().hash(hash);
        let size = self.targets.get_size();
        size.x.hash(hash);
        size.y.hash(hash);
        self.targets.get_tile_size().to_bits().hash(hash);
        for target in &self.targets {
            match target {
                Some(position) => {
                    1u8.hash(hash);
                    position.x.to_bits().hash(hash);
                    position.y.to_bits().hash(hash);
                }
                None => 0u8.hash(hash),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flow_leads_around_a_wall() {
        let mut map = Map::new(vec2(s!(320.0), s!(320.0)));
        map.fill_rect(
            vec2(s!(160.0), s!(0.0)),
            vec2(s!(176.0), s!(280.0)),
            Tile::Wall,
        );
        let goal = vec2(s!(300.0), s!(20.0));
        let flow = FlowField::new(&map, goal, &vec![0; map.tiles.get_tile_count()]);

        let mut pos = vec2(s!(20.0), s!(20.0));
        for _ in 0..2000 {
            pos = map.collide(pos + flow.steer(pos, s!(1.0)), s!(1.6));
            assert!(!map.is_wall(map.tiles.position_to_tile(pos)));
        }
        assert!(pos.distance(goal) < s!(2.0), "stopped at {pos}");
    }

    #[test]
    fn open_ground_pulls_straight_to_the_goal() {
        let map = Map::new(vec2(s!(320.0), s!(320.0)));
        let goal = vec2(s!(300.0), s!(90.0));
        let flow = FlowField::new(&map, goal, &vec![0; map.tiles.get_tile_count()]);
        let start = vec2(s!(20.0), s!(260.0));

        assert!(
            flow.steer(start, s!(1.0))
                .distance((goal - start).normalize())
                < s!(1e-3)
        );
    }

    #[test]
    fn crowded_gap_is_avoided() {
        let mut map = Map::new(vec2(s!(320.0), s!(320.0)));
        map.fill_rect(
            vec2(s!(160.0), s!(48.0)),
            vec2(s!(176.0), s!(272.0)),
            Tile::Wall,
        );
        let mut load = vec![0; map.tiles.get_tile_count()];
        // fill the upper gap with standing units
        for y in 0..6 {
            for x in 18..24 {
                load[map.tiles.tile_to_index(ivec2(x, y)).unwrap()] = 18 * LOAD_SCALE;
            }
        }
        let flow = FlowField::new(&map, vec2(s!(300.0), s!(150.0)), &load);

        // slightly above the middle, so the upper gap is the shorter way
        assert!(flow.steer(vec2(s!(40.0), s!(140.0)), s!(1.0)).y > s!(0.0));
    }
}

#[cfg(test)]
mod fixed_tests {
    use super::*;
    #[test]
    fn arrivals_require_visibility() {
        let mut map = Map::new(SimVec2::from_ints(80, 80));
        let goal = SimVec2::from_ints(44, 40);
        let start = SimVec2::from_ints(28, 40);
        let field = FlowField::new(&map, goal, &vec![0; map.tiles.get_tile_count()]);
        assert!(field.reached(&map, start, s!(16)));
        assert!(!field.reached(&map, start, s!(15)));
        map.fill_rect(
            SimVec2::from_ints(32, 0),
            SimVec2::from_ints(40, 80),
            Tile::Wall,
        );
        assert!(!field.reached(&map, start, s!(16)));
        assert!(map.can_see(start, SimVec2::from_ints(28, 60)));
        assert!(!map.can_see(start, goal));
        assert!(map.can_see(start, start));
    }
}

#[cfg(test)]
mod gameplay6_tests {
    use super::*;
    #[test]
    fn ponds_are_expensive_and_water_does_not_block_fire() {
        let mut map = Map::new(SimVec2::from_ints(160, 160));
        map.fill_rect(
            SimVec2::from_ints(64, 48),
            SimVec2::from_ints(96, 112),
            Tile::Pond,
        );
        let start = SimVec2::from_ints(40, 80);
        let goal = SimVec2::from_ints(120, 80);
        let flow = FlowField::new(&map, goal, &vec![0; map.tiles.get_tile_count()]);
        assert_ne!(flow.direction(start).unwrap().y, s!(0));
        assert!(map.is_open(ivec2(9, 9)));
        map.fill_rect(
            SimVec2::from_ints(64, 48),
            SimVec2::from_ints(96, 112),
            Tile::Water,
        );
        assert!(!map.can_pass(start, goal, s!(1)));
        assert!(map.can_shoot(start, goal));
        map.fill_rect(
            SimVec2::from_ints(64, 48),
            SimVec2::from_ints(96, 112),
            Tile::Mountain,
        );
        assert!(!map.can_shoot(start, goal));
    }
}
