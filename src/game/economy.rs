//! Finite deposits, deterministic worker jobs and construction.
use std::hash::{Hash, Hasher};
use crate::{map::TILE_SIZE, s, sim_math::*};
use super::{Building, BuildingId, BuildingKind, Game, Position, TeamMember, Weapons};

pub const LOAD: u32 = 20;
const WORK_RANGE: SimScalar = s!(9);
const EXTRACT_TICKS: u32 = 40;

#[derive(Clone, Copy, Debug)]
pub struct ResourceDeposit { pub position: SimVec2, pub remaining: u32 }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Job { Idle, Mine(usize), Deliver(BuildingId), Build(BuildingId) }

#[derive(Clone, Copy, Debug)]
pub struct Worker { pub cargo: u32, job: Job, timer: u32, manual: bool }
impl Default for Worker {
    fn default() -> Self { Self { cargo: 0, job: Job::Idle, timer: 0, manual: false } }
}
impl Worker {
    pub(super) fn hash_state(&self, hash: &mut impl Hasher) {
        self.cargo.hash(hash); self.job.hash(hash); self.timer.hash(hash); self.manual.hash(hash);
    }
}

impl Game {
    pub fn deposits(&self) -> &[ResourceDeposit] { &self.deposits }

    pub fn spawn_worker(&mut self, pos: SimVec2, team: TeamMember) -> hecs::Entity {
        let id = self.spawn_unit(pos, team);
        self.entities.insert(id, (Worker::default(), Weapons::new(None, None))).unwrap();
        id
    }

    pub(crate) fn generate_deposits(&mut self, seed: u64, spawns: &[SimVec2]) {
        let Some(&first) = spawns.first() else { return };
        let open = self.map.nearest_open(first + SimVec2::from_ints(0, 40));
        let reachable = self.map.reachable(self.map.tiles.position_to_tile(open));
        let size = self.map.tiles.get_size();
        // One finite deposit per roughly 96x96 world units; stable seeded jitter.
        for y in (5..size.y-5).step_by(12) {
            for x in (5..size.x-5).step_by(12) {
                let h = seed.wrapping_add((x as u64).wrapping_mul(0x9e3779b97f4a7c15))
                    ^ (y as u64).wrapping_mul(0xbf58476d1ce4e5b9);
                let h = (h ^ (h >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                let tile = ivec2(x + (h % 5) as i32 - 2, y + ((h >> 8) % 5) as i32 - 2);
                let Some(i) = self.map.tiles.tile_to_index(tile) else { continue };
                let p = self.map.tiles.tile_to_position(tile) + SimVec2::splat(TILE_SIZE / s!(2));
                if reachable[i] && self.map.collide(p, s!(3)) == p {
                    self.deposits.push(ResourceDeposit { position: p, remaining: 400 + ((h >> 16) % 5) as u32 * 100 });
                }
            }
        }
        // Symmetric, guaranteed nearby starter deposits.
        for &spawn in spawns {
            for offset in [SimVec2::from_ints(0, -88), SimVec2::from_ints(0, 88)] {
                let p = spawn + offset;
                if self.map.tiles.position_to_index(p).is_some_and(|i| reachable[i]) && self.map.collide(p, s!(3)) == p {
                    self.deposits.push(ResourceDeposit { position: p, remaining: 600 });
                }
            }
        }
    }

    /// A manual move pauses automation until arrival. Clicking a deposit or
    /// unfinished building directs the worker to it immediately.
    pub(super) fn assign_worker_command(&mut self, units: &[hecs::Entity], point: SimVec2) {
        for &id in units {
            let Ok(team) = self.entities.get::<&TeamMember>(id).map(|t| t.0) else { continue };
            let job = self.buildings.iter().find(|b| b.team == team && b.construction != 0 && point == point.clamp(b.min,b.max()))
                .map(|b| Job::Build(b.id)).or_else(|| self.deposits.iter().enumerate()
                    .find(|(_,d)| d.remaining != 0 && d.position.distance_squared(point) <= s!(100)).map(|(i,_)| Job::Mine(i)));
            if let Ok(mut w) = self.entities.get::<&mut Worker>(id) {
                w.job = Job::Idle; w.timer = 0; w.manual = job.is_none();
                // Replan on the next tick, after the player order is installed.
                if let Some(job) = job { w.job = job; }
            }
        }
    }

    fn job_point(&self, job: Job, pos: SimVec2) -> Option<SimVec2> {
        match job {
            Job::Idle => None,
            Job::Mine(i) => self.deposits.get(i).filter(|d| d.remaining != 0).map(|d| d.position),
            Job::Build(id) | Job::Deliver(id) => {
                let b = self.building(id)?;
                if (b.construction != 0) != matches!(job, Job::Build(_)) { return None; }
                let near = pos.clamp(b.min, b.max());
                let center = (b.min + b.max()) / s!(2);
                let delta = (near - center).normalize_or_zero();
                Some(self.map.nearest_open(near + delta * s!(4)))
            }
        }
    }

    fn closest_building(&self, team: hecs::Entity, pos: SimVec2, pred: impl Fn(&Building) -> bool) -> Option<BuildingId> {
        self.buildings.iter().filter(|b| b.team == team && pred(b))
            .min_by_key(|b| (pos.distance_squared(pos.clamp(b.min,b.max())), b.id)).map(|b| b.id)
    }

    pub(super) fn update_workers(&mut self) {
        let mut workers: Vec<_> = self.entities.query::<(hecs::Entity, &Worker, &Position, &TeamMember)>()
            .iter().map(|(id,w,p,t)| (id,*w,p.0,t.0)).collect();
        workers.sort_unstable_by_key(|w| w.0);
        for (id, mut w, pos, team) in workers {
            if self.eliminated.contains(&team) { continue; }
            if w.manual {
                let tasks = self.entities.get::<&super::Tasks>(id).unwrap();
                if !tasks.queue.is_empty() && !tasks.active_post().is_some_and(|p| p.phase == super::units::PostPhase::Hold) { continue; }
                w.manual = false;
            }
            if w.job == Job::Idle || self.job_point(w.job,pos).is_none() {
                w.job = if w.cargo > 0 {
                    self.closest_building(team,pos,|b| b.construction == 0 && matches!(b.kind, BuildingKind::Warehouse))
                        .or_else(|| self.closest_building(team,pos,|b| matches!(b.kind,BuildingKind::Headquarters)))
                        .map_or(Job::Idle, Job::Deliver)
                } else if let Some(b) = self.closest_building(team,pos,|b| b.construction != 0) {
                    Job::Build(b)
                } else {
                    self.deposits.iter().enumerate().filter(|(_,d)| d.remaining != 0)
                        .min_by_key(|(i,d)| (pos.distance_squared(d.position), *i)).map_or(Job::Idle, |(i,_)| Job::Mine(i))
                };
                w.timer = 0;
            }
            let Some(point) = self.job_point(w.job,pos) else {
                *self.entities.get::<&mut Worker>(id).unwrap() = w;
                continue;
            };
            let close = match w.job {
                Job::Build(b) | Job::Deliver(b) => self.building(b).is_some_and(|b| pos.distance_squared(pos.clamp(b.min,b.max())) <= WORK_RANGE * WORK_RANGE),
                _ => pos.distance_squared(point) <= WORK_RANGE * WORK_RANGE,
            };
            if close {
                self.clear_orders([id]);
                match w.job {
                    Job::Mine(i) => {
                        w.timer += 1;
                        if w.timer >= EXTRACT_TICKS {
                            let d = &mut self.deposits[i];
                            let amount = (LOAD - w.cargo).min(d.remaining);
                            d.remaining -= amount; w.cargo += amount; w.job = Job::Idle; w.timer = 0;
                        }
                    }
                    Job::Deliver(_) => {
                        let amount = self.resources.entry(team).or_default();
                        *amount = amount.saturating_add(w.cargo);
                        w.cargo = 0; w.job = Job::Idle;
                    }
                    Job::Build(b) => {
                        if let Ok(i) = self.buildings.binary_search_by_key(&b, |b| b.id) {
                            self.buildings[i].construction = self.buildings[i].construction.saturating_sub(1);
                        }
                    }
                    Job::Idle => {}
                }
            } else {
                // A job persists across ticks. Reissue only when its destination changes.
                let current = self.entities.get::<&super::Tasks>(id).unwrap().queue.back().and_then(|o| self.orders.get(o)).map(|o| o.destination);
                if current.is_none_or(|p| p.distance_squared(point) > s!(144)) {
                    self.order([id], point, false);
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
    fn workers_extract_deplete_and_deliver() {
        let mut game = Game::new(SimVec2::from_ints(320,320));
        let team = game.spawn_team();
        game.place_building(team, SimVec2::from_ints(64,64), BuildingKind::Warehouse);
        game.deposits.push(ResourceDeposit { position: SimVec2::from_ints(90,64), remaining: 13 });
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
        let id = g.buildings()[0].id;
        assert!(!g.queue_building_task(t,id,super::super::BuildingTask::MakeUnit));
        g.spawn_worker(SimVec2::from_ints(85,64),TeamMember(t));
        for _ in 0..180 { g.update(); }
        assert_eq!(g.building(id).unwrap().construction,0);
        assert!(!g.can_queue_task(t,id,super::super::BuildingTask::MakeCannon));
        assert!(g.queue_building_task(t,id,super::super::BuildingTask::UpgradeSpeed));
        assert!(!g.queue_building_task(t,id,super::super::BuildingTask::UpgradeSpeed));
    }
}
