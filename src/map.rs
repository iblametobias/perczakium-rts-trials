use std::{cmp::Reverse, collections::BinaryHeap};

use macroquad::math::{IVec2, Vec2, ivec2, vec2};
use rayon::prelude::*;

use crate::grid::Grid;

pub const TILE_SIZE: f32 = 8.0;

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

    /// Walks every tile the segment crosses
    fn clear_line(&self, a: Vec2, b: Vec2) -> bool {
        let (a, b) = (a / TILE_SIZE, b / TILE_SIZE);
        let mut tile = a.floor().as_ivec2();
        let end = b.floor().as_ivec2();

        let d = b - a;
        let step = d.signum().as_ivec2();
        let t_delta = d.recip().abs();
        let mut t = ((tile.as_vec2() + step.max(IVec2::ZERO).as_vec2() - a) / d).abs();

        for _ in 0..(end - tile).abs().element_sum() {
            if !self.is_open(tile) { return false; }

            if t.x < t.y {
                t.x += t_delta.x;
                tile.x += step.x;
            } else {
                t.y += t_delta.y;
                tile.y += step.y;
            }
        }

        self.is_open(end)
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

/// Directions towards a single goal, shared by every unit heading there
pub struct FlowField {
    goal:       Vec2,
    directions: Grid<Vec2>,
    direct:     Vec<bool>,
}

impl FlowField {
    pub fn new(map: &Map, goal: Vec2) -> Self {
        let size = map.tiles.get_size().as_uvec2();
        let count = map.tiles.get_tile_count();

        let mut directions: Grid<Vec2> = Grid::new(size, TILE_SIZE);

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

        // Dijkstra outwards from the goal
        let mut cost = vec![u32::MAX; count];
        let mut queue = BinaryHeap::new();

        if let Some(start) = map.tiles.position_to_index(goal) {
            cost[start] = 0;
            queue.push(Reverse((0, start)));
        }

        while let Some(Reverse((c, i))) = queue.pop() {
            if c > cost[i] { continue; }

            let tile = map.tiles.index_to_tile(i);
            for (d, step) in NEIGHBORS {
                if !map.can_step(tile, d) { continue; }

                let Some(n) = map.tiles.tile_to_index(tile + d) else { continue };
                if c + step < cost[n] {
                    cost[n] = c + step;
                    queue.push(Reverse((c + step, n)));
                }
            }
        }

        for i in 0..count {
            if cost[i] == u32::MAX { continue; }

            let tile = map.tiles.index_to_tile(i);

            let best = NEIGHBORS.iter()
                .filter(|&&(d, _)| map.can_step(tile, d))
                .filter_map(|&(d, step)| {
                    let n = map.tiles.tile_to_index(tile + d)?;
                    (cost[n] < cost[i]).then(|| (cost[n] + step, d))
                })
                .min_by_key(|&(c, _)| c);

            if let Some((_, d)) = best {
                directions[i] = d.as_vec2().normalize();
            }
        }

        // line of sight is the expensive part
        let centers: Vec<Vec2> = (0..count)
            .map(|i| map.tiles.index_to_position(i) + Vec2::splat(TILE_SIZE / 2.0))
            .collect();

        let direct = centers.into_par_iter()
            .map(|center| {
                // two parallel rays, so units do not get steered into corners
                let side = (goal - center).normalize_or_zero().perp() * (TILE_SIZE * 0.4);

                map.clear_line(center + side, goal) && map.clear_line(center - side, goal)
            })
            .collect();

        Self { goal, directions, direct }
    }

    /// Desired movement, length 0..=1. Slows down within `arrival_radius` of a visible goal
    pub fn steer(&self, position: Vec2, arrival_radius: f32) -> Vec2 {
        let Some(i) = self.directions.position_to_index(position) else {
            return Vec2::ZERO;
        };

        if self.direct[i] {
            ((self.goal - position) / arrival_radius).clamp_length_max(1.0)
        } else {
            self.directions[i]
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
        let flow = FlowField::new(&map, goal);

        let mut pos = vec2(20.0, 20.0);
        for _ in 0..2000 {
            pos = map.collide(pos + flow.steer(pos, 1.0), 1.6);
            assert!(!map.is_wall(map.tiles.position_to_tile(pos)));
        }
        assert!(pos.distance(goal) < 2.0, "stopped at {pos}");
    }
}
