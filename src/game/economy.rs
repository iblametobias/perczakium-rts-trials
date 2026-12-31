//! Finite deposits, deterministic worker jobs and construction.
use std::hash::{Hash, Hasher};
use crate::{map::TILE_SIZE, s, sim_math::*};
use super::{Building, BuildingKind, Construction, Footprint, Game, Position, Resources, TeamMember, Tasks, building::BuildingSite, economy_flow::EconomicFlowKey};
use hecs::Entity;

pub const LOAD: u32 = 20;
pub(super) const WORK_RANGE: SimScalar = s!(9);
const EXTRACT_TICKS: u32 = 40;

#[derive(Clone, Copy, Debug)]
pub struct ResourceDeposit { pub position: SimVec2, pub remaining: u32 }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Job { Idle, Mine(usize), Deliver(Entity), Build(Entity) }

#[derive(Clone, Copy, Debug)]
pub struct Worker { pub cargo: u32, job: Job, timer: u32, manual: bool }
impl Default for Worker {
    fn default() -> Self { Self { cargo: 0, job: Job::Idle, timer: 0, manual: false } }
}
impl Worker {
    pub(super) fn pause(&mut self) { self.job = Job::Idle; self.timer = 0; self.manual = true; }
    pub(super) fn hash_state(&self, hash: &mut impl Hasher) {
        self.cargo.hash(hash); self.job.hash(hash); self.timer.hash(hash); self.manual.hash(hash);
    }
}

impl Game {
    pub fn deposits(&self) -> &[ResourceDeposit] { &self.economy_state.deposits }

    pub fn spawn_worker(&mut self, pos: SimVec2, team: TeamMember) -> hecs::Entity {
        self.spawn_typed_unit(pos, team, super::UnitKind::Worker)
    }

    pub(crate) fn generate_deposits(&mut self, seed: u64, spawns: &[SimVec2]) {
        use std::{cmp::Reverse, collections::{BTreeMap, BinaryHeap}};
        use crate::map::NEIGHBORS;

        let Some(&first) = spawns.first() else { return };
        let map = &self.map;
        let middle = self.map_border / s!(2);
        let half = SimVec2::splat(TILE_SIZE / s!(2));
        let center = |i| map.tiles.index_to_position(i) + half;
        let inward = |spawn: SimVec2| spawn + (middle - spawn).normalize_or_zero() * s!(96);
        // HQs already occupy their footprints. Start outside the first HQ.
        let open = map.nearest_open(inward(first));
        let reachable = map.reachable(map.tiles.position_to_tile(open));
        let nearest = |point: SimVec2| reachable.iter().enumerate()
            .filter(|&(_, &yes)| yes)
            .min_by_key(|&(i, _)| (center(i).distance_squared(point), i))
            .map(|(i, _)| i);
        let Some(hub) = nearest(middle) else { return };
        let starts: Vec<_> = spawns.iter().filter_map(|&p| nearest(inward(p))).collect();

        // One seeded shortest-path tree connects all players to a common
        // contested hub. Bias route costs by coarse terrain noise so the
        // veins meander through open terrain instead of crossing walls.
        let n = reachable.len();
        let mut distance = vec![u32::MAX; n];
        let mut parent = vec![usize::MAX; n];
        let mut heap = BinaryHeap::new();
        let noise = |tile: TileVec2| {
            let mut h = seed ^ ((tile.x / 7) as u64).wrapping_mul(0x9e3779b97f4a7c15)
                ^ ((tile.y / 7) as u64).wrapping_mul(0xbf58476d1ce4e5b9);
            h = (h ^ (h >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            ((h ^ (h >> 27)) % 13) as u32
        };
        distance[hub] = 0;
        heap.push(Reverse((0u32, hub)));
        let mut pending = starts.iter().copied().collect::<std::collections::BTreeSet<_>>();
        while let Some(Reverse((cost, i))) = heap.pop() {
            if cost != distance[i] { continue; }
            pending.remove(&i);
            if pending.is_empty() { break; }
            let tile = map.tiles.index_to_tile(i);
            for (d, step) in NEIGHBORS {
                if !map.can_step(tile, d) { continue; }
                let j = map.tiles.tile_to_index(tile + d).unwrap();
                let next = cost + step + noise(tile + d);
                if next < distance[j] {
                    distance[j] = next;
                    parent[j] = i;
                    heap.push(Reverse((next, j)));
                }
            }
        }

        // Deposit nodes roughly every 16–24 world units, with much smaller
        // reserves near bases. Shared portions of veins only get one node.
        let mut nodes = BTreeMap::<usize, u32>::new();
        for start in starts {
            let mut i = start;
            let mut steps = 0;
            loop {
                if steps % 2 == 0 || i == hub {
                    let p = center(i);
                    if map.collide(p, s!(3)) == p {
                        let from_base = spawns.iter().map(|&base| p.distance(base)).min().unwrap();
                        let amount = if from_base < s!(160) { 80 }
                            else if from_base < s!(320) { 160 }
                            else { 320 + noise(map.tiles.index_to_tile(i)) * 10 };
                        nodes.insert(i, amount);
                    }
                }
                if i == hub || parent[i] == usize::MAX { break; }
                i = parent[i];
                steps += 1;
            }
        }
        self.economy_state.deposits = nodes.into_iter().map(|(i, remaining)| ResourceDeposit {
            position: center(i), remaining,
        }).collect();
    }

    /// Workers explicitly assigned a job skip military order creation. Other
    /// selected units (including workers given ordinary moves) keep normal orders.
    pub(super) fn assign_worker_command(&mut self, units: &[hecs::Entity], point: SimVec2) -> Vec<hecs::Entity> {
        let mut ordinary = Vec::new();
        // One immutable geometry snapshot for this command, not one per worker.
        let mut sites = None;
        for &id in units {
            if !self.entities.satisfies::<&Worker>(id) { ordinary.push(id); continue; }
            let Ok(team) = self.entities.get::<&TeamMember>(id).map(|t| t.0) else { continue; };
            let job = sites.get_or_insert_with(|| self.building_sites()).iter().find(|b| b.team == team && b.construction != 0 && point == point.clamp(b.min,b.max()))
                .map(|b| Job::Build(b.id)).or_else(|| self.economy_state.deposits.iter().enumerate()
                    .find(|(_,d)| d.remaining != 0 && d.position.distance_squared(point) <= s!(100)).map(|(i,_)| Job::Mine(i)));
            let assigned = if let Some(job) = job
                && let Ok(mut w) = self.entities.get::<&mut Worker>(id)
                && !self.is_eliminated(team)
            {
                w.job = job; w.timer = 0; w.manual = false;
                true
            } else { false };
            if assigned { self.clear_orders([id]); } else { ordinary.push(id); }
        }
        ordinary
    }

    fn job_valid(&self, job: Job) -> bool {
        match job {
            Job::Idle => false,
            Job::Mine(i) => self.economy_state.deposits.get(i).is_some_and(|d| d.remaining != 0),
            Job::Build(id) | Job::Deliver(id) => self.entities.get::<&Construction>(id)
                .is_ok_and(|c| (c.0 != 0) == matches!(job, Job::Build(_))),
        }
    }

    fn job_key(&self, job: Job) -> Option<EconomicFlowKey> {
        match job {
            Job::Idle => None,
            Job::Mine(i) => Some(EconomicFlowKey::Deposit(i)),
            Job::Build(id) | Job::Deliver(id) => Some(EconomicFlowKey::Building(id)),
        }.filter(|_| self.job_valid(job))
    }

    fn closest_building(&self, team: hecs::Entity, pos: SimVec2, pred: impl Fn(&BuildingSite) -> bool) -> Option<Entity> {
        self.entities.query::<(Entity, &Building, &TeamMember, &Footprint, &Construction)>().iter()
            .filter(|(_, _, t, _, _)| t.0 == team)
            .map(|(id, b, t, f, c)| BuildingSite { id, kind: b.kind, team: t.0, min: f.min, size: f.size, construction: c.0 })
            .filter(|b| pred(b))
            .min_by_key(|b| (pos.distance_squared(pos.clamp(b.min,b.max())), b.id)).map(|b| b.id)
    }

    pub(super) fn update_workers(&mut self) {
        let mut workers: Vec<_> = self.entities.query::<(hecs::Entity, &Worker, &Position, &TeamMember)>()
            .iter().map(|(id,w,p,t)| (id,*w,p.0,t.0)).collect();
        workers.sort_unstable_by_key(|w| w.0);
        for (id, mut w, pos, team) in workers {
            if self.is_eliminated(team) { continue; }
            if w.manual {
                let tasks = self.entities.get::<&super::Tasks>(id).unwrap();
                if tasks.hold.is_some() || (!tasks.queue.is_empty() && !tasks.active_post().is_some_and(|p| p.phase == super::units::PostPhase::Hold)) { continue; }
                w.manual = false;
            }
            if !self.job_valid(w.job) {
                let dropoff = if w.cargo > 0 {
                    self.closest_building(team,pos,|b| b.construction == 0 && matches!(b.kind, BuildingKind::Warehouse))
                        .or_else(|| self.closest_building(team,pos,|b| b.construction == 0 && matches!(b.kind,BuildingKind::Headquarters)))
                } else { None };
                w.job = if let Some(b) = dropoff { Job::Deliver(b) }
                else if let Some(b) = self.closest_building(team,pos,|b| b.construction != 0) {
                    Job::Build(b)
                } else if w.cargo == LOAD { Job::Idle }
                else {
                    self.economy_state.deposits.iter().enumerate().filter(|(_,d)| d.remaining != 0)
                        .min_by_key(|(i,d)| (pos.distance_squared(d.position), *i)).map_or(Job::Idle, |(i,_)| Job::Mine(i))
                };
                w.timer = 0;
            }
            let Some(key) = self.job_key(w.job) else {
                self.clear_orders([id]);
                *self.entities.get::<&mut Worker>(id).unwrap() = w;
                continue;
            };
            let close = match w.job {
                Job::Build(b) | Job::Deliver(b) => self.entities.get::<&Footprint>(b).is_ok_and(|f| pos.distance_squared(pos.clamp(f.min,f.max())) <= WORK_RANGE * WORK_RANGE),
                Job::Mine(i) => {
                    let point = self.economy_state.deposits[i].position;
                    pos.distance_squared(point) <= WORK_RANGE * WORK_RANGE && self.map.can_see(pos, point)
                }
                Job::Idle => false,
            };
            if close {
                self.clear_orders([id]);
                match w.job {
                    Job::Mine(i) => {
                        w.timer += 1;
                        if w.timer >= EXTRACT_TICKS {
                            let d = &mut self.economy_state.deposits[i];
                            let amount = (LOAD - w.cargo).min(d.remaining);
                            d.remaining -= amount; w.cargo += amount; w.job = Job::Idle; w.timer = 0;
                        }
                    }
                    Job::Deliver(_) => {
                        if let Ok(mut amount) = self.entities.get::<&mut Resources>(team) {
                            amount.0 = amount.0.saturating_add(w.cargo);
                        }
                        w.cargo = 0; w.job = Job::Idle;
                    }
                    Job::Build(b) => {
                        if let Ok(construction) = self.entities.query_one_mut::<&mut Construction>(b) {
                            construction.0 = construction.0.saturating_sub(1);
                        }
                    }
                    Job::Idle => {}
                }
            } else {
                // The destination is a stable resource/building identity. Workers
                // do not allocate orders or formations for repeated work trips.
                let tasks = self.entities.query_one_mut::<&mut Tasks>(id).unwrap();
                if tasks.economy != Some(key) {
                    *tasks = Tasks::default();
                    tasks.economy = Some(key);
                }
            }
            *self.entities.get::<&mut Worker>(id).unwrap() = w;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workers_share_a_destination_without_military_orders() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        game.economy_state.deposits.push(ResourceDeposit { position: SimVec2::from_ints(260, 160), remaining: 10000 });
        let workers: Vec<_> = (0..32).map(|i| game.spawn_worker(
            SimVec2::from_ints(40 + i % 8 * 5, 120 + i / 8 * 5), TeamMember(team))).collect();
        game.update();
        assert_eq!(game.economic_flow_stats().built, 1);
        assert!(game.navigation.orders.is_empty() && game.navigation.flows.is_empty());
        for id in workers {
            assert_eq!(game.entities.get::<&Tasks>(id).unwrap().economy, Some(EconomicFlowKey::Deposit(0)));
        }
        assert_eq!(game.flow_batch_stats(), (0, 0));
        for _ in 0..15 { game.update(); }
        assert_eq!(game.economic_flow_stats().built, 1);
    }

    #[test]
    fn economic_fields_are_reused_on_round_trips() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        assert!(game.place_building(team, SimVec2::from_ints(64, 64), BuildingKind::Warehouse));
        game.economy_state.deposits.push(ResourceDeposit { position: SimVec2::from_ints(125, 64), remaining: 1000 });
        game.spawn_worker(SimVec2::from_ints(95, 64), TeamMember(team));
        for _ in 0..480 { game.update(); }
        let stats = game.economic_flow_stats();
        assert!(game.resources(team) >= 40, "resources: {}", game.resources(team));
        assert_eq!(stats.built, 2, "{stats:?}");
        assert_eq!(stats.cached, 2);
        assert!(stats.cache_hits > 0);
        assert!(game.navigation.orders.is_empty());
        assert_eq!(game.flow_batch_stats(), (0, 0));
    }

    #[test]
    fn workers_deliver_from_all_four_sides() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        assert!(game.place_building(team, SimVec2::from_ints(160, 160), BuildingKind::Warehouse));
        for (x, y) in [(100, 160), (220, 160), (160, 100), (160, 220)] {
            let id = game.spawn_worker(SimVec2::from_ints(x, y), TeamMember(team));
            game.entities.get::<&mut Worker>(id).unwrap().cargo = LOAD;
        }
        for _ in 0..120 { game.update(); }
        assert_eq!(game.resources(team), 4 * LOAD);
        assert_eq!(game.economic_flow_stats().built, 1);
        assert!(game.navigation.orders.is_empty());
    }

    #[test]
    fn worker_routes_around_a_wall_to_mine() {
        use crate::map::Tile;
        let mut game = Game::new(SimVec2::from_ints(256, 256));
        let team = game.spawn_team();
        game.map.fill_rect(SimVec2::from_ints(96, 0), SimVec2::from_ints(112, 128), Tile::Wall);
        game.economy_state.deposits.push(ResourceDeposit { position: SimVec2::from_ints(152, 64), remaining: 100 });
        let worker = game.spawn_worker(SimVec2::from_ints(64, 64), TeamMember(team));
        for _ in 0..350 {
            game.update();
            let pos = game.entities.get::<&Position>(worker).unwrap().0;
            assert!(game.map.is_open(game.map.tiles.position_to_tile(pos)));
        }
        assert_eq!(game.entities.get::<&Worker>(worker).unwrap().cargo, LOAD);
        assert_eq!(game.economic_flow_stats().built, 1);
    }

    #[test]
    fn economic_commands_and_manual_orders_stay_separate() {
        use super::super::Command;
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        let ore = SimVec2::from_ints(260, 160);
        game.economy_state.deposits.push(ResourceDeposit { position: ore, remaining: 1000 });
        let worker = game.spawn_worker(SimVec2::from_ints(40, 100), TeamMember(team));
        let soldier = game.spawn_unit(SimVec2::from_ints(40, 120), TeamMember(team));
        game.queue_next_command(Command::Order { units: vec![worker, soldier], destination: ore, append: false }).unwrap();
        game.update();
        assert_eq!(game.entities.get::<&Tasks>(worker).unwrap().economy, Some(EconomicFlowKey::Deposit(0)));
        assert_eq!(game.entities.get::<&Tasks>(soldier).unwrap().queue.len(), 1);
        game.queue_next_command(Command::Order { units: vec![worker], destination: SimVec2::from_ints(40, 220), append: false }).unwrap();
        game.update();
        let tasks = game.entities.get::<&Tasks>(worker).unwrap();
        assert!(tasks.economy.is_none() && tasks.queue.len() == 1);
        assert!(game.entities.get::<&Worker>(worker).unwrap().manual);
    }

    #[test]
    fn worker_navigation_is_deterministic_across_terrain_edits() {
        use crate::map::Tile;
        let setup = || {
            let mut game = Game::new(SimVec2::from_ints(1024, 1024));
            let team = game.spawn_team();
            game.economy_state.deposits.push(ResourceDeposit { position: SimVec2::from_ints(800, 700), remaining: 10000 });
            for y in 0..8 { game.spawn_worker(SimVec2::from_ints(100, 100 + y * 5), TeamMember(team)); }
            game
        };
        let run = |threads| rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| {
            let mut game = setup();
            let mut hashes = Vec::new();
            for i in 0..50 {
                if i == 2 || i == 20 {
                    game.set_tile(SimVec2::from_ints(400, 400), if i == 2 { Tile::Wall } else { Tile::Open });
                }
                game.update();
                hashes.push(game.state_hash());
                assert!(game.economic_flow_stats().last_pops <= 8192);
            }
            assert_eq!(game.economic_flow_stats().built, 2);
            hashes
        });
        assert_eq!(run(1), run(4));
    }

    /// Reproducible worker-only workload. Run with:
    /// cargo test --lib worker_pathfinding_profile -- --ignored --nocapture
    #[test]
    #[ignore = "performance fixture"]
    fn worker_pathfinding_profile() {
        use crate::profiler::Profiler;
        let mut game = Game::new(SimVec2::from_ints(1920, 1080));
        let team = game.spawn_team();
        for (x, y) in [(300, 240), (900, 240), (300, 720), (900, 720)] {
            assert!(game.place_building(team, SimVec2::from_ints(x - 80, y), BuildingKind::Warehouse));
            game.economy_state.deposits.push(ResourceDeposit { position: SimVec2::from_ints(x, y), remaining: 10000 });
            for i in 0..16 { game.spawn_worker(SimVec2::from_ints(x - 50 + (i % 4) * 5, y - 10 + (i / 4) * 5), TeamMember(team)); }
        }
        let mut p = Profiler::new();
        for _ in 0..240 { p.measure_tick(|| game.update()); }
        eprintln!("64 workers, 4 deposits, 4 warehouses, 240 ticks: {}", p.get_stats());
        eprintln!("Resources: {}, military batches/waits: {:?}", game.resources(team), game.flow_batch_stats());
        eprintln!("Economic flows: {:?}", game.economic_flow_stats());
        for (name, profile) in game.take_profilers() { eprintln!("{name}: {}", profile.get_stats()); }
    }

    #[test]
    fn workers_extract_deplete_and_deliver() {
        let mut game = Game::new(SimVec2::from_ints(320,320));
        let team = game.spawn_team();
        game.place_building(team, SimVec2::from_ints(64,64), BuildingKind::Warehouse);
        game.economy_state.deposits.push(ResourceDeposit { position: SimVec2::from_ints(90,64), remaining: 13 });
        game.spawn_worker(SimVec2::from_ints(90,64), TeamMember(team));
        for _ in 0..100 { game.update(); }
        assert_eq!(game.deposits()[0].remaining, 0);
        assert_eq!(game.resources(team), 13);
    }
    #[test]
    fn blueprint_requires_worker_and_upgrade_is_one_time() {
        let mut g = Game::new(SimVec2::from_ints(320,320));
        let t = g.spawn_team();
        g.set_starting_resources(t, 1000);
        assert!(g.buy_building(t,SimVec2::from_ints(64,64),super::super::BuildingType::Producer));
        let id = g.buildings().next().unwrap().id;
        assert!(!g.queue_building_task(t,id,super::super::BuildingTask::MakeUnit));
        g.spawn_worker(SimVec2::from_ints(85,64),TeamMember(t));
        for _ in 0..180 { g.update(); }
        assert_eq!(g.building(id).unwrap().construction,0);
        assert!(!g.can_queue_task(t,id,super::super::BuildingTask::MakeCannon));
        assert!(g.queue_building_task(t,id,super::super::BuildingTask::UpgradeSpeed));
        assert!(!g.queue_building_task(t,id,super::super::BuildingTask::UpgradeSpeed));
    }
}
