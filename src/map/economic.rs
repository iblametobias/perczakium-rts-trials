//! Compact, static, incremental reverse Dijkstra for economic destinations.
//! No crowd snapshots, string pulling over the whole map, or background waits.
use super::{Map, NEIGHBORS, TILE_SIZE, WALL_COST};
use crate::{s, sim_math::*};
use std::collections::VecDeque;

const GOAL: u8 = 9;
const SETTLED: u8 = 0x80;
const COMPUTED: u16 = 1 << 9;
const NEAR_WALL: u16 = 1 << 8;
const BUCKETS: usize = 140 + WALL_COST as usize + 1;
const REVERSE: [u8; 8] = [1, 0, 3, 2, 7, 6, 5, 4];
const LOOKAHEAD: usize = 4;

/// Lazily memoized terrain edges and wall penalties, shared by every economic
/// field until the terrain changes. One entry costs two bytes per map tile.
pub(crate) struct EconomyTerrain(Vec<u16>);

impl EconomyTerrain {
    pub(crate) fn new(map: &Map) -> Self {
        Self(vec![0; map.tiles.get_tile_count()])
    }

    fn edges(&mut self, map: &Map, i: usize) -> u16 {
        let entry = &mut self.0[i];
        if *entry & COMPUTED != 0 {
            return *entry;
        }
        let tile = map.tiles.index_to_tile(i);
        let mut edges = COMPUTED;
        for (k, (d, _)) in NEIGHBORS.iter().enumerate() {
            if map.is_wall(tile + *d) {
                edges |= NEAR_WALL;
            }
            if map.can_step(tile, *d) {
                edges |= 1 << k;
            }
        }
        *entry = edges;
        edges
    }
}

/// One byte per tile. Unsettled/unreachable tiles are not usable. A settled
/// entry points to its lower-cost predecessor or is itself an interaction tile.
pub(crate) struct EconomicField {
    directions: Vec<u8>,
    digest: u64,
}

impl EconomicField {
    fn new(map: &Map) -> Self {
        Self {
            directions: vec![0; map.tiles.get_tile_count()],
            digest: 0xcbf29ce484222325,
        }
    }

    fn settle(&mut self, i: usize) {
        self.directions[i] |= SETTLED;
        // An incremental deterministic fingerprint avoids scanning every cached
        // map-sized field whenever lockstep asks for a state hash.
        self.digest ^= i as u64;
        self.digest = self.digest.wrapping_mul(0x100000001b3);
        self.digest ^= u64::from(self.directions[i]);
        self.digest = self.digest.wrapping_mul(0x100000001b3);
    }

    pub(crate) fn digest(&self) -> u64 {
        self.digest
    }

    fn direction(&self, map: &Map, tile: TileVec2) -> Option<u8> {
        let code = self.directions[map.tiles.tile_to_index(tile)?];
        (code & SETTLED != 0).then_some(code & !SETTLED)
    }

    /// Follow a few predecessors and choose the furthest reachable waypoint.
    /// This keeps the little per-unit smoothing bound independent of map size.
    pub(crate) fn steer(&self, map: &Map, pos: SimVec2, radius: SimScalar) -> Option<SimVec2> {
        let start = map.tiles.position_to_tile(pos);
        let mut tile = start;
        let mut code = self.direction(map, tile)?;
        let center = |t| map.tiles.tile_to_position(t) + SimVec2::splat(TILE_SIZE / s!(2));
        let mut candidates = [center(start); LOOKAHEAD + 1];
        let mut len = 1;
        for _ in 0..LOOKAHEAD {
            if code == GOAL {
                break;
            }
            tile = tile + NEIGHBORS[usize::from(code - 1)].0;
            candidates[len] = center(tile);
            len += 1;
            code = self.direction(map, tile).expect("settled predecessor");
        }
        for &target in candidates[..len].iter().rev() {
            if map.can_pass(pos, target, radius)
                && (target == candidates[0]
                    || target == candidates[1.min(len - 1)]
                    || !map.crosses_pond(pos, target))
            {
                return Some((target - pos).normalize_or_zero());
            }
        }
        // A collision can push a unit into a narrow corner; head for the
        // current tile's interior before trying the next waypoint again.
        Some((candidates[0] - pos).normalize_or_zero())
    }
}

/// Dial's circular bucket queue. The maximum edge cost is 146, so 147 buckets
/// suffice. FIFO insertion order and fixed neighbour order break ties.
pub(crate) struct EconomicSearch {
    pub(crate) field: EconomicField,
    costs: Vec<u32>,
    buckets: [VecDeque<(u32, usize)>; BUCKETS],
    cursor: u32,
    queued: usize,
    pub(crate) pops: usize,
}

impl EconomicSearch {
    pub(crate) fn new(map: &Map, seeds: &[usize]) -> Self {
        let mut search = Self {
            field: EconomicField::new(map),
            costs: vec![u32::MAX; map.tiles.get_tile_count()],
            buckets: std::array::from_fn(|_| VecDeque::new()),
            cursor: 0,
            queued: 0,
            pops: 0,
        };
        for &i in seeds {
            if !map.tiles[i].pathable() || search.costs[i] == 0 {
                continue;
            }
            search.costs[i] = 0;
            search.field.directions[i] = GOAL;
            search.push(0, i);
        }
        search
    }

    fn push(&mut self, cost: u32, i: usize) {
        self.buckets[cost as usize % BUCKETS].push_back((cost, i));
        self.queued += 1;
    }

    pub(crate) fn done(&self) -> bool {
        self.queued == 0
    }

    /// Counts all queue pops, including stale entries. Each live pop performs
    /// at most eight relaxations. Results are published only on simulation ticks.
    pub(crate) fn advance(&mut self, map: &Map, terrain: &mut EconomyTerrain, budget: usize) {
        for _ in 0..budget {
            if self.done() {
                break;
            }
            while self.buckets[self.cursor as usize % BUCKETS].is_empty() {
                self.cursor += 1;
            }
            let (c, i) = self.buckets[self.cursor as usize % BUCKETS]
                .pop_front()
                .unwrap();
            debug_assert_eq!(c, self.cursor);
            self.queued -= 1;
            self.pops += 1;
            if c != self.costs[i] {
                continue;
            }
            self.field.settle(i);
            let edges = terrain.edges(map, i);
            let wall = if edges & NEAR_WALL != 0 { WALL_COST } else { 0 };
            let tile = map.tiles.index_to_tile(i);
            for (k, (d, step)) in NEIGHBORS.iter().enumerate() {
                if edges & (1 << k) == 0 {
                    continue;
                }
                let n = map.tiles.tile_to_index(tile + *d).expect("terrain edge");
                let total = c + *step * map.tiles[i].cost_multiplier() + wall;
                if total < self.costs[n] {
                    self.costs[n] = total;
                    self.field.directions[n] = REVERSE[k] + 1;
                    self.push(total, n);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Tile;
    use std::{cmp::Reverse, collections::BinaryHeap};

    #[test]
    fn bucket_search_matches_heap_dijkstra_and_budget() {
        let mut map = Map::new(SimVec2::from_ints(320, 320));
        map.fill_rect(
            SimVec2::from_ints(144, 0),
            SimVec2::from_ints(160, 256),
            Tile::Wall,
        );
        let seeds = [
            map.tiles.tile_to_index(ivec2(5, 5)).unwrap(),
            map.tiles.tile_to_index(ivec2(30, 30)).unwrap(),
        ];
        let mut terrain = EconomyTerrain::new(&map);
        let mut search = EconomicSearch::new(&map, &seeds);
        search.advance(&map, &mut terrain, 15);
        assert_eq!(search.pops, 15);
        assert!(!search.done());
        while !search.done() {
            search.advance(&map, &mut terrain, 17);
        }

        let mut expected = vec![u32::MAX; map.tiles.get_tile_count()];
        let mut heap = BinaryHeap::new();
        for i in seeds {
            expected[i] = 0;
            heap.push(Reverse((0, i)));
        }
        while let Some(Reverse((c, i))) = heap.pop() {
            if c != expected[i] {
                continue;
            }
            let tile = map.tiles.index_to_tile(i);
            let wall = if NEIGHBORS.iter().any(|(d, _)| map.is_wall(tile + *d)) {
                WALL_COST
            } else {
                0
            };
            for (d, step) in NEIGHBORS {
                if !map.can_step(tile, d) {
                    continue;
                }
                let n = map.tiles.tile_to_index(tile + d).unwrap();
                let total = c + step * map.tiles[i].cost_multiplier() + wall;
                if total < expected[n] {
                    expected[n] = total;
                    heap.push(Reverse((total, n)));
                }
            }
        }
        assert_eq!(search.costs, expected);
        for (i, &cost) in expected.iter().enumerate() {
            let code = search.field.directions[i];
            if cost == u32::MAX {
                assert_eq!(code, 0);
                continue;
            }
            assert_ne!(code & SETTLED, 0);
            let code = code & !SETTLED;
            if code == GOAL {
                assert_eq!(cost, 0);
                continue;
            }
            let parent = map.tiles.index_to_tile(i) + NEIGHBORS[usize::from(code - 1)].0;
            assert!(expected[map.tiles.tile_to_index(parent).unwrap()] < cost);
        }
    }
}
