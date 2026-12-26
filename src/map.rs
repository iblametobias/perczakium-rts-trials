use std::hash::{Hash, Hasher};
use std::{cmp::Reverse, collections::BinaryHeap};

use macroquad::math::{IVec2, Vec2, ivec2, vec2};

use crate::grid::Grid;

pub const TILE_SIZE: f32 = 8.0;

/// Path costs are in tenths of a tile
const CROWD_COST: u32 = 3;
const MAX_CROWD_COST: u32 = 60;
const WALL_COST: u32 = 6;
const PULL_SLACK: u32 = 12;

const NEIGHBORS: [(IVec2, u32); 8] = [
    (ivec2( 1,  0), 10), (ivec2(-1,  0), 10), (ivec2( 0,  1), 10), (ivec2( 0, -1), 10),
    (ivec2( 1,  1), 14), (ivec2(-1,  1), 14), (ivec2( 1, -1), 14), (ivec2(-1, -1), 14),
];

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    #[default]
    Open,
    Wall,
}

#[derive(Clone)]
pub struct Map {
    pub tiles: Grid<Tile>,
}

impl Map {
    pub fn new(size: Vec2) -> Self {
        Self {
            tiles: Grid::new((size / TILE_SIZE).ceil().as_uvec2(), TILE_SIZE),
        }
    }

    pub fn is_open(&self, tile: IVec2) -> bool {
        self.tiles.get(tile) == Some(&Tile::Open)
    }

    pub fn is_wall(&self, tile: IVec2) -> bool {
        self.tiles.get(tile) == Some(&Tile::Wall)
    }

    /// Returns true if the tile changed
    pub fn set(&mut self, position: Vec2, tile: Tile) -> bool {
        match self.tiles.get_mut(self.tiles.position_to_tile(position)) {
            Some(t) if *t != tile => { *t = tile; true }
            _ => false,
        }
    }

    pub fn fill_rect(&mut self, min: Vec2, max: Vec2, tile: Tile) {
        let a = self.tiles.position_to_tile(min);
        let b = self.tiles.position_to_tile(max - Vec2::splat(0.001));

        for y in a.y..=b.y {
            for x in a.x..=b.x {
                if let Some(t) = self.tiles.get_mut(ivec2(x, y)) { *t = tile; }
            }
        }
    }

    /// Diagonal steps are not allowed to cut wall corners
    fn can_step(&self, from: IVec2, d: IVec2) -> bool {
        self.is_open(from + d)
            && (d.x == 0 || d.y == 0
                || (self.is_open(from + ivec2(d.x, 0)) && self.is_open(from + ivec2(0, d.y))))
    }

    /// Walks every tile the segment crosses. False on a wall, or once the
    /// penalties after the first tile add up to more than `budget`
    fn clear_line(&self, a: Vec2, b: Vec2, penalty: &[u32], budget: u32) -> bool {
        let (a, b) = (a / TILE_SIZE, b / TILE_SIZE);
        let mut tile = a.floor().as_ivec2();
        let end = b.floor().as_ivec2();

        let d = b - a;
        let step = d.signum().as_ivec2();
        let t_delta = d.recip().abs();
        let mut t = ((tile.as_vec2() + step.max(IVec2::ZERO).as_vec2() - a) / d).abs();

        let mut spent = 0;

        for _ in 0..(end - tile).abs().element_sum() {
            if !self.is_open(tile) { return false; }

            if t.x < t.y {
                t.x += t_delta.x;
                tile.x += step.x;
            } else {
                t.y += t_delta.y;
                tile.y += step.y;
            }

            let Some(i) = self.tiles.tile_to_index(tile) else { return false };
            spent += penalty.get(i).copied().unwrap_or(0);
            if spent > budget { return false; }
        }

        self.is_open(end)
    }

    /// Whether no wall lies on the straight line between two points
    pub fn can_see(&self, a: Vec2, b: Vec2) -> bool {
        self.clear_line(a, b, &[], 0)
    }

    /// Extra cost of each tile, from the crowd around it and from nearby walls
    fn penalties(&self, load: &[u32]) -> Vec<u32> {
        (0..self.tiles.get_tile_count())
            .map(|i| {
                let tile = self.tiles.index_to_tile(i);
                let mut crowd = load[i];
                let mut wall = 0;

                for (d, _) in NEIGHBORS {
                    let Some(n) = self.tiles.tile_to_index(tile + d) else { continue };
                    crowd += load[n];
                    if self.tiles[n] == Tile::Wall { wall = WALL_COST; }
                }

                (crowd * CROWD_COST / 9).min(MAX_CROWD_COST) + wall
            })
            .collect()
    }

    /// Returns the position of a circle after pushing it out of walls
    pub fn collide(&self, mut pos: Vec2, radius: f32) -> Vec2 {
        let center = self.tiles.position_to_tile(pos);

        // center inside a wall: leave through the closest open side
        if self.is_wall(center) {
            let min = self.tiles.tile_to_position(center);
            let max = min + Vec2::splat(TILE_SIZE);

            let exit = [
                (ivec2(-1, 0), vec2(min.x - radius, pos.y)),
                (ivec2( 1, 0), vec2(max.x + radius, pos.y)),
                (ivec2(0, -1), vec2(pos.x, min.y - radius)),
                (ivec2(0,  1), vec2(pos.x, max.y + radius)),
            ]
                .into_iter()
                .filter(|&(d, _)| self.is_open(center + d))
                .map(|(_, p)| p)
                .min_by(|a, b| a.distance_squared(pos).total_cmp(&b.distance_squared(pos)));

            return exit.unwrap_or(pos);
        }

        let a = self.tiles.position_to_tile(pos - Vec2::splat(radius));
        let b = self.tiles.position_to_tile(pos + Vec2::splat(radius));

        for y in a.y..=b.y {
            for x in a.x..=b.x {
                if !self.is_wall(ivec2(x, y)) { continue; }

                let min = self.tiles.tile_to_position(ivec2(x, y));
                let closest = pos.clamp(min, min + Vec2::splat(TILE_SIZE));
                let delta = pos - closest;
                let d2 = delta.length_squared();

                if d2 > 0.0 && d2 < radius * radius {
                    pos = closest + delta * (radius / d2.sqrt());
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
            match tile {
                Tile::Open => 0u8.hash(hash),
                Tile::Wall => 1u8.hash(hash),
            }
        }
    }
}

/// Waypoints towards a single goal, shared by every unit heading there
pub struct FlowField {
    goal:    Vec2,
    targets: Grid<Option<Vec2>>,
}

impl FlowField {
    /// `load` is the weight of the units standing on each tile
    pub fn new(map: &Map, goal: Vec2, load: &[u32]) -> Self {
        let count = map.tiles.get_tile_count();
        let mut targets: Grid<Option<Vec2>> = Grid::new(map.tiles.get_size().as_uvec2(), TILE_SIZE);

        // a goal inside a wall or off the map moves to the closest open tile
        let mut goal = goal;
        if !map.is_open(map.tiles.position_to_tile(goal)) {
            let half = Vec2::splat(TILE_SIZE / 2.0);
            if let Some(closest) = (0..count)
                .filter(|&i| map.tiles[i] == Tile::Open)
                .map(|i| map.tiles.index_to_position(i) + half)
                .min_by(|a, b| a.distance_squared(goal).total_cmp(&b.distance_squared(goal)))
            {
                goal = closest;
            }
        }

        let penalty = map.penalties(load);
        let half = Vec2::splat(TILE_SIZE / 2.0);

        // Dijkstra outwards from the goal
        let mut cost = vec![u32::MAX; count];
        let mut next = vec![usize::MAX; count];
        // penalties collected on the way from a tile to the goal
        let mut crowding = vec![0; count];
        let mut queue = BinaryHeap::new();

        if let Some(start) = map.tiles.position_to_index(goal) {
            cost[start] = 0;
            targets[start] = Some(goal);
            queue.push(Reverse((0, start)));
        }

        while let Some(Reverse((c, i))) = queue.pop() {
            if c > cost[i] { continue; }

            // string pull: skip ahead to the next tile's waypoint if it is visible.
            // Tiles pop in cost order, so that waypoint is already final
            if next[i] != usize::MAX {
                let parent = next[i];
                crowding[i] = crowding[parent] + penalty[parent];

                let center = map.tiles.index_to_position(i) + half;
                let pulled = targets[parent].filter(|&target| {
                    let Some(t) = map.tiles.position_to_index(target) else { return false };
                    let budget = crowding[i] - crowding[t] + PULL_SLACK;
                    // two parallel rays, so units do not get steered into corners
                    let side = (target - center).normalize_or_zero().perp() * (TILE_SIZE * 0.4);

                    map.clear_line(center + side, target, &penalty, budget)
                        && map.clear_line(center - side, target, &penalty, budget)
                });

                targets[i] = pulled.or(Some(map.tiles.index_to_position(parent) + half));
            }

            let tile = map.tiles.index_to_tile(i);
            for (d, step) in NEIGHBORS {
                if !map.can_step(tile, d) { continue; }

                let Some(n) = map.tiles.tile_to_index(tile + d) else { continue };
                let total = c + step + penalty[i];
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
    pub fn reached(&self, map: &Map, position: Vec2, radius: f32) -> bool {
        position.distance_squared(self.goal) <= radius * radius && map.can_see(position, self.goal)
    }

    /// Desired movement, length 0..=1. Slows down within `arrival_radius` of a visible goal
    pub fn steer(&self, position: Vec2, arrival_radius: f32) -> Vec2 {
        let Some(&Some(target)) = self.targets.position_to_index(position).map(|i| &self.targets[i]) else {
            return Vec2::ZERO;
        };

        if target == self.goal {
            ((target - position) / arrival_radius).clamp_length_max(1.0)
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
        let mut map = Map::new(vec2(320.0, 320.0));
        map.fill_rect(vec2(160.0, 0.0), vec2(176.0, 280.0), Tile::Wall);
        let goal = vec2(300.0, 20.0);
        let flow = FlowField::new(&map, goal, &vec![0; map.tiles.get_tile_count()]);

        let mut pos = vec2(20.0, 20.0);
        for _ in 0..2000 {
            pos = map.collide(pos + flow.steer(pos, 1.0), 1.6);
            assert!(!map.is_wall(map.tiles.position_to_tile(pos)));
        }
        assert!(pos.distance(goal) < 2.0, "stopped at {pos}");
    }

    #[test]
    fn open_ground_pulls_straight_to_the_goal() {
        let map = Map::new(vec2(320.0, 320.0));
        let goal = vec2(300.0, 90.0);
        let flow = FlowField::new(&map, goal, &vec![0; map.tiles.get_tile_count()]);
        let start = vec2(20.0, 260.0);

        assert!(flow.steer(start, 1.0).distance((goal - start).normalize()) < 1e-3);
    }

    #[test]
    fn crowded_gap_is_avoided() {
        let mut map = Map::new(vec2(320.0, 320.0));
        map.fill_rect(vec2(160.0, 48.0), vec2(176.0, 272.0), Tile::Wall);
        let mut load = vec![0; map.tiles.get_tile_count()];
        // fill the upper gap with standing units
        for y in 0..6 {
            for x in 18..24 {
                load[map.tiles.tile_to_index(ivec2(x, y)).unwrap()] = 18;
            }
        }
        let flow = FlowField::new(&map, vec2(300.0, 150.0), &load);

        // slightly above the middle, so the upper gap is the shorter way
        assert!(flow.steer(vec2(40.0, 140.0), 1.0).y > 0.0);
    }
}
