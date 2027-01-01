//! Economic destinations outlive individual worker trips. Their pathfinding
//! budget is expressed in queue pops rather than milliseconds for lockstep.
use super::{Footprint, Game, ResourceDeposit, Tasks, Worker, economy::WORK_RANGE};
use crate::{
    map::{
        Map, TILE_SIZE,
        economic::{EconomicField, EconomicSearch, EconomyTerrain},
    },
    s,
    sim_math::*,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    hash::{Hash, Hasher},
};

/// A building's construction and delivery jobs share the same perimeter field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum EconomicFlowKey {
    Deposit(usize),
    Building(hecs::Entity),
}

/// Maximum aggregate economic Dijkstra queue pops each tick, including stale
/// entries. Military batches retain their existing deterministic apply delay.
const ECONOMIC_POP_BUDGET: usize = 8192;
const CACHE_FIELDS: usize = 64;
const CACHE_BYTES: usize = 32 * 1024 * 1024;
const DIRECT_RANGE: SimScalar = s!(96);

#[derive(Clone, Copy)]
struct Goal {
    min: SimVec2,
    max: SimVec2,
    building: bool,
}

impl EconomicFlowKey {
    fn goal(self, deposits: &[ResourceDeposit], world: &hecs::World) -> Option<Goal> {
        match self {
            Self::Deposit(i) => {
                let d = deposits.get(i).filter(|d| d.remaining != 0)?;
                Some(Goal {
                    min: d.approach(),
                    max: d.approach(),
                    building: false,
                })
            }
            Self::Building(id) => {
                let b = world.get::<&Footprint>(id).ok()?;
                Some(Goal {
                    min: b.min,
                    max: b.max(),
                    building: true,
                })
            }
        }
    }
}

impl Goal {
    fn seeds(self, map: &Map, border: SimVec2) -> Vec<usize> {
        let radius = crate::example::TEST_UNIT_COLLIDER.radius;
        let lo = map
            .tiles
            .position_to_tile(self.min - SimVec2::splat(WORK_RANGE));
        let hi = map
            .tiles
            .position_to_tile(self.max + SimVec2::splat(WORK_RANGE));
        let mut seeds = Vec::new();
        // Every open tile center inside interaction range is a zero-cost
        // source. In particular, buildings have sources on every open side.
        for y in lo.y..=hi.y {
            for x in lo.x..=hi.x {
                let tile = ivec2(x, y);
                if !map.is_open(tile) {
                    continue;
                }
                let p = map.tiles.tile_to_position(tile) + SimVec2::splat(TILE_SIZE / s!(2));
                if p.x < radius
                    || p.y < radius
                    || p.x > border.x - radius
                    || p.y > border.y - radius
                {
                    continue;
                }
                if p.distance_squared(p.clamp(self.min, self.max)) > WORK_RANGE * WORK_RANGE {
                    continue;
                }
                if map.collide(p, radius) != p || (!self.building && !map.can_see(p, self.min)) {
                    continue;
                }
                seeds.push(map.tiles.tile_to_index(tile).unwrap());
            }
        }
        seeds
    }

    /// Cheap local fallback while a field is queued or not yet expanded here.
    /// No map-wide nearest-open search, no new order, no new field.
    fn direct(self, map: &Map, pos: SimVec2, radius: SimScalar) -> SimVec2 {
        let near = pos.clamp(self.min, self.max);
        let target = if self.building {
            near + (pos - near).normalize_or_zero() * s!(4)
        } else {
            near
        };
        if pos.distance_squared(target) <= DIRECT_RANGE * DIRECT_RANGE
            && map.can_pass(pos, target, radius)
            && !map.crosses_pond(pos, target)
        {
            (target - pos).normalize_or_zero()
        } else {
            SimVec2::ZERO
        }
    }
}

struct Cached {
    field: EconomicField,
    last_used: usize,
}

#[derive(Default)]
pub(super) struct EconomicNavigation {
    cache: BTreeMap<EconomicFlowKey, Cached>,
    pending: VecDeque<EconomicFlowKey>,
    search: Option<(EconomicFlowKey, EconomicSearch)>,
    terrain: Option<EconomyTerrain>,
    // Diagnostic counters only. They never influence simulation decisions.
    built: usize,
    cache_hits: usize,
    last_pops: usize,
    previous_active: BTreeSet<EconomicFlowKey>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct EconomicFlowStats {
    pub cached: usize,
    pub pending: usize,
    pub built: usize,
    pub cache_hits: usize,
    pub last_pops: usize,
}

impl EconomicNavigation {
    pub(super) fn invalidate(&mut self) {
        self.cache.clear();
        self.pending.clear();
        self.search = None;
        self.terrain = None;
        self.previous_active.clear();
        self.last_pops = 0;
    }

    pub(super) fn steer(
        &self,
        key: EconomicFlowKey,
        map: &Map,
        pos: SimVec2,
        radius: SimScalar,
        deposits: &[ResourceDeposit],
        world: &hecs::World,
    ) -> SimVec2 {
        let field = self.cache.get(&key).map(|c| &c.field).or_else(|| {
            self.search
                .as_ref()
                .filter(|(k, _)| *k == key)
                .map(|(_, s)| &s.field)
        });
        field
            .and_then(|f| f.steer(map, pos, radius))
            .unwrap_or_else(|| {
                key.goal(deposits, world)
                    .map_or(SimVec2::ZERO, |g| g.direct(map, pos, radius))
            })
    }

    fn evict(&mut self, active: &BTreeSet<EconomicFlowKey>, tiles: usize) {
        let cap = CACHE_FIELDS.min(CACHE_BYTES / tiles.max(1)).max(1);
        // Keep all active fields pinned. Evict unused fields in deterministic
        // LRU order, with the key breaking ties. Active routes do not thrash.
        while self.cache.len() > cap {
            let victim = self
                .cache
                .iter()
                .filter(|(k, _)| !active.contains(k))
                .min_by_key(|(k, c)| (c.last_used, **k))
                .map(|(&k, _)| k);
            let Some(victim) = victim else {
                break;
            };
            self.cache.remove(&victim);
        }
    }

    pub(super) fn hash_state(&self, hash: &mut impl Hasher) {
        // Worker-free replays retain the original digest.
        if self.cache.is_empty() && self.pending.is_empty() && self.search.is_none() {
            return;
        }
        1u8.hash(hash);
        self.cache.len().hash(hash);
        for (key, c) in &self.cache {
            key.hash(hash);
            c.last_used.hash(hash);
            c.field.digest().hash(hash);
        }
        self.pending.hash(hash);
        self.search.is_some().hash(hash);
        if let Some((key, search)) = &self.search {
            key.hash(hash);
            search.pops.hash(hash);
            search.field.digest().hash(hash);
        }
        // Terrain memoization and diagnostic counters are derivable and do
        // not affect scheduling or path costs.
    }
}

impl Game {
    pub fn economic_flow_stats(&self) -> EconomicFlowStats {
        let nav = &self.navigation.economic;
        EconomicFlowStats {
            cached: nav.cache.len(),
            pending: nav.pending.len() + usize::from(nav.search.is_some()),
            built: nav.built,
            cache_hits: nav.cache_hits,
            last_pops: nav.last_pops,
        }
    }

    pub(super) fn update_economic_fields(&mut self) {
        let map = &self.map;
        let deposits = &self.economy_state.deposits;
        let world = &self.entities;
        let mut active: BTreeSet<_> = self
            .entities
            .query::<(&Worker, &Tasks)>()
            .iter()
            .filter_map(|(_, tasks)| tasks.economy)
            .collect();
        active.retain(|key| key.goal(deposits, world).is_some());
        let nav = &mut self.navigation.economic;
        nav.last_pops = 0;
        nav.cache
            .retain(|key, _| key.goal(deposits, world).is_some());
        nav.pending.retain(|key| active.contains(key));
        if nav
            .search
            .as_ref()
            .is_some_and(|(key, _)| key.goal(deposits, world).is_none())
        {
            nav.search = None;
        }
        let building = nav.search.as_ref().map(|(key, _)| *key);
        for &key in &active {
            if let Some(cached) = nav.cache.get_mut(&key) {
                cached.last_used = self.tick;
                if !nav.previous_active.contains(&key) {
                    nav.cache_hits += 1;
                }
            } else if building != Some(key) && !nav.pending.contains(&key) {
                nav.pending.push_back(key);
            }
        }
        nav.previous_active.clone_from(&active);

        // Start at most one map-sized search per tick. Keep its frontier even
        // if workers stop briefly to extract or unload, so round trips reuse it.
        if nav.search.is_none()
            && let Some(key) = nav.pending.pop_front()
        {
            let seeds = key
                .goal(deposits, world)
                .unwrap()
                .seeds(map, self.map_border);
            nav.search = Some((key, EconomicSearch::new(map, &seeds)));
            nav.terrain.get_or_insert_with(|| EconomyTerrain::new(map));
        }
        if let Some((_, search)) = &mut nav.search {
            let before = search.pops;
            search.advance(map, nav.terrain.as_mut().unwrap(), ECONOMIC_POP_BUDGET);
            nav.last_pops = search.pops - before;
            if search.done() {
                let (key, search) = nav.search.take().unwrap();
                nav.cache.insert(
                    key,
                    Cached {
                        field: search.field,
                        last_used: self.tick,
                    },
                );
                nav.built += 1;
            }
        }
        nav.evict(&active, map.tiles.get_tile_count());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        game::{BuildingInfo, BuildingKind},
        map::Tile,
    };

    #[test]
    fn lru_evicts_inactive_fields_without_thrashing_active_routes() {
        let map = Map::new(SimVec2::from_ints(16, 16));
        let mut nav = EconomicNavigation::default();
        for i in 0..6 {
            nav.cache.insert(
                EconomicFlowKey::Deposit(i),
                Cached {
                    field: EconomicSearch::new(&map, &[]).field,
                    last_used: i,
                },
            );
        }
        let active = BTreeSet::from([EconomicFlowKey::Deposit(0)]);
        // Pretend the map is big enough for just four fields in the cache.
        nav.evict(&active, CACHE_BYTES / 4);
        assert_eq!(nav.cache.len(), 4);
        assert!(nav.cache.contains_key(&EconomicFlowKey::Deposit(0)));
        assert!(!nav.cache.contains_key(&EconomicFlowKey::Deposit(1)));
        assert!(!nav.cache.contains_key(&EconomicFlowKey::Deposit(2)));
        assert!(nav.cache.contains_key(&EconomicFlowKey::Deposit(5)));
    }

    #[test]
    fn terrain_edits_discard_completed_and_partial_economic_routes() {
        let mut game = Game::new(SimVec2::from_ints(1024, 1024));
        let team = game.spawn_team();
        game.economy_state.deposits.push(ResourceDeposit {
            position: SimVec2::from_ints(860, 860),
            remaining: 1000,
            kind: super::super::ResourceKind::Mold,
            access: None,
        });
        game.spawn_worker(SimVec2::from_ints(100, 100), super::super::TeamMember(team));
        game.update();
        assert_eq!(
            game.navigation.economic.search.as_ref().unwrap().1.pops,
            ECONOMIC_POP_BUDGET
        );
        game.set_tile(SimVec2::from_ints(400, 400), Tile::Wall);
        game.update();
        assert_eq!(
            game.navigation.economic.search.as_ref().unwrap().1.pops,
            ECONOMIC_POP_BUDGET
        );
        for _ in 0..10 {
            game.update();
        }
        assert_eq!(game.economic_flow_stats().built, 1);
        assert_eq!(game.economic_flow_stats().cached, 1);
        game.set_tile(SimVec2::from_ints(400, 400), Tile::Open);
        game.update();
        assert_eq!(game.economic_flow_stats().cached, 0);
        assert_eq!(
            game.navigation.economic.search.as_ref().unwrap().1.pops,
            ECONOMIC_POP_BUDGET
        );
        for _ in 0..10 {
            game.update();
        }
        assert_eq!(game.economic_flow_stats().built, 2);
    }

    #[test]
    fn building_sources_cover_all_accessible_sides() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        assert!(game.place_building(team, SimVec2::from_ints(160, 160), BuildingKind::Warehouse));
        let b = game.buildings().next().unwrap();
        let goal = EconomicFlowKey::Building(b.id)
            .goal(&[], &game.entities)
            .unwrap();
        let seeds = goal.seeds(&game.map, game.map_border);
        let center = |i| game.map.tiles.index_to_position(i) + SimVec2::splat(TILE_SIZE / s!(2));
        let predicates: [fn(SimVec2, &BuildingInfo) -> bool; 4] = [
            |p: SimVec2, b: &BuildingInfo| p.x < b.min.x,
            |p: SimVec2, b: &BuildingInfo| p.x > b.max().x,
            |p: SimVec2, b: &BuildingInfo| p.y < b.min.y,
            |p: SimVec2, b: &BuildingInfo| p.y > b.max().y,
        ];
        for predicate in predicates {
            assert!(seeds.iter().any(|&i| predicate(center(i), &b)));
        }
        assert!(seeds.iter().all(|&i| game.map.tiles[i] == Tile::Open));
    }
}
