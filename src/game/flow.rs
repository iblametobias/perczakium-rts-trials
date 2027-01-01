use crate::{s, sim_math::*};
use std::{
    hash::{Hash, Hasher},
    sync::{Arc, OnceLock, mpsc},
};

use crate::map::{FlowField, LOAD_SCALE, Map};

use crate::example::TEST_UNIT_SPEED;

use super::{
    Game, OrderId, Position, Tasks, Velocity,
    determinism::{StateHasher, hash_vec2},
};

/// Every flow field is refreshed once in this many ticks
const REPATH_TICKS: usize = 12;
/// A batch of flow fields is applied this many ticks after it is submitted
pub const APPLY_DELAY: usize = 3;
/// Most fields in one batch, so that many orders cannot make it late
pub(super) const MAX_BATCH: usize = 8;

/// A team settling around its goal does not count as a crowd for itself
const GOAL_CALM_RADIUS: SimScalar = s!(160.0);

/// Tunable constants of crowd avoidance. Part of the simulation's rules: every
/// peer in a lockstep game has to use the same values
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrowdParams {
    /// false weighs units by speed alone, ignoring their direction
    pub directional: bool,
    /// Weight of a unit moving along with the group at full speed
    pub occupancy: SimScalar,
    /// Added for one that does not help the group forward
    pub slow: SimScalar,
    /// Added on top for one moving against the group at full speed
    pub opposing: SimScalar,
    /// Exponent of the slowness term
    pub gamma: u32,
    /// Path cost of one unit of average weight around a tile, in tenths of a tile
    pub cost: u32,
    /// Most that the crowd can add to a tile
    pub max_cost: u32,
}

impl Default for CrowdParams {
    fn default() -> Self {
        Self {
            directional: true,
            occupancy: s!(1.0),
            slow: s!(2.0),
            opposing: s!(2.0),
            gamma: 2,
            cost: 3,
            max_cost: 60,
        }
    }
}

impl CrowdParams {
    /// Crowd weight of one unit, in `1 / LOAD_SCALE` units. `direction` is where the
    /// routed group wants to go from the unit's position, of length 0 or 1. It is
    /// None for a unit of that group, which is judged by its speed alone
    #[cfg(test)]
    fn weight(&self, direction: Option<SimVec2>, velocity: SimVec2) -> u32 {
        self.weight_at_speed(direction, velocity, TEST_UNIT_SPEED)
    }

    fn weight_at_speed(
        &self,
        direction: Option<SimVec2>,
        velocity: SimVec2,
        reference_speed: SimScalar,
    ) -> u32 {
        if !self.directional {
            let stuck = velocity.length_squared() < s!(25.0);
            return if stuck { 3 * LOAD_SCALE } else { LOAD_SCALE };
        }

        // forward speed as a fraction of the group's: 1 along, -1 against
        let forward = match direction {
            Some(direction) => direction.dot(velocity),
            None => velocity.length(),
        };
        let along = div(forward, reference_speed).clamp(s!(-1), s!(1));
        let slow = s!(1).strict_sub(along.max(s!(0)));
        let against = (-along).max(s!(0));
        let slowness = (0..self.gamma).fold(s!(1), |v, _| v.strict_mul(slow));

        let weight =
            self.occupancy + self.slow.strict_mul(slowness) + self.opposing.strict_mul(against);

        weight
            .strict_mul(SimScalar::strict_from_num(LOAD_SCALE))
            .round()
            .to_num()
    }
}

/// Flow fields get their own threads. In the global pool a long field build holds
/// up the parallel steering and collisions of the tick that is running
fn flow_pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        rayon::ThreadPoolBuilder::new()
            .num_threads((cores / 2).max(1))
            .thread_name(|i| format!("flow-{i}"))
            .build()
            .expect("flow field thread pool")
    })
}

/// Owns everything it reads, so it can run while the game moves on
struct FlowJob {
    order: OrderId,
    map: Arc<Map>,
    destination: SimVec2,
    load: Vec<u32>,
    crowd: CrowdParams,
    clearance: SimScalar,
}

pub(super) struct FlowBatch {
    pub(super) apply_tick: usize,
    pub(super) input_hash: u64,
    pub(super) fields: mpsc::Receiver<Vec<(OrderId, FlowField)>>,
}

impl Game {
    /// Call after editing `map` directly
    pub fn rebuild_flow_fields(&mut self) {
        self.navigation.economic.invalidate();
        self.reform_blocked();
        let orders: Vec<_> = self.navigation.orders.keys().copied().collect();
        for id in orders {
            self.request(id);
        }
    }

    /// Batches applied so far, and how many of them the main thread had to wait for
    pub fn flow_batch_stats(&self) -> (usize, usize) {
        (self.navigation.batches, self.navigation.waits)
    }

    /// False while the batch due on the next tick is still being built. A caller
    /// that waits for this never blocks in `update`
    pub fn can_update(&mut self) -> bool {
        let Some(batch) = &mut self.navigation.batch else {
            return true;
        };
        if batch.apply_tick != self.tick + 1 {
            return true;
        }

        match batch.fields.try_recv() {
            Ok(built) => {
                // put it back for `apply_batch`
                let (sender, fields) = mpsc::channel();
                let _ = sender.send(built);
                batch.fields = fields;
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            // `apply_batch` reports the dead job
            Err(mpsc::TryRecvError::Disconnected) => true,
        }
    }

    fn request(&mut self, id: OrderId) {
        if !self.navigation.pending.contains(&id) {
            self.navigation.pending.push_back(id);
        }
    }

    /// Refreshes one order's field at a time, to spread the cost over ticks
    pub(super) fn repath(&mut self, active: &[OrderId]) {
        if active.is_empty() || self.tick % (REPATH_TICKS / active.len()).max(1) != 0 {
            return;
        }

        let id = active[self.navigation.repath_cursor % active.len()];
        self.navigation.repath_cursor += 1;
        self.request(id);
    }

    /// Applies the batch that is due, then submits pending orders if none is in flight
    pub(super) fn update_flow_fields(&mut self) {
        let due = self
            .navigation
            .batch
            .as_ref()
            .is_some_and(|b| b.apply_tick == self.tick);
        let submit =
            !self.navigation.pending.is_empty() && (due || self.navigation.batch.is_none());

        if !due && !submit {
            return;
        }

        if due {
            self.apply_batch();
        }
        if submit {
            self.submit_batch();
        }
    }

    fn apply_batch(&mut self) {
        let Some(batch) = self.navigation.batch.take() else {
            return;
        };

        let fields = batch.fields.try_recv().unwrap_or_else(|_| {
            self.navigation.waits += 1;
            batch.fields.recv().expect("flow field job died")
        });
        self.navigation.batches += 1;

        for (id, flow) in fields {
            // the order may have been cancelled while its field was being built
            if self.navigation.orders.contains_key(&id) {
                self.navigation.flows.insert(id, flow);
            }
        }
    }

    fn submit_batch(&mut self) {
        use rayon::prelude::*;

        // units waiting for a first field go ahead of refreshes
        self.navigation
            .pending
            .make_contiguous()
            .sort_by_key(|id| self.navigation.flows.contains_key(id));
        let count = self.navigation.pending.len().min(MAX_BATCH);
        let ids: Vec<_> = self.navigation.pending.drain(..count).collect();

        let map = Arc::new(self.map.clone());
        let jobs: Vec<_> = ids
            .into_iter()
            .map(|id| {
                let order = &self.navigation.orders[&id];
                let destination = if order.clearance > s!(1.6) {
                    order.anchor
                } else {
                    order.destination
                };
                let clearance = order.clearance;

                FlowJob {
                    order: id,
                    map: map.clone(),
                    destination,
                    load: self.crowd_load(id, destination),
                    crowd: self.crowd,
                    clearance,
                }
            })
            .collect();

        // Hash submitted inputs, not the timing-dependent state of the receiver.
        let mut hash = StateHasher::default();
        map.hash_state(&mut hash);
        jobs.len().hash(&mut hash);
        for job in &jobs {
            job.order.hash(&mut hash);
            hash_vec2(job.destination, &mut hash);
            job.clearance.to_bits().hash(&mut hash);
            (job.load.len() as u64).hash(&mut hash);
            for v in &job.load {
                v.hash(&mut hash);
            }
        }
        let input_hash = hash.finish();

        let (sender, fields) = mpsc::channel();
        flow_pool().spawn(move || {
            let built = jobs
                .into_par_iter()
                .map(|job| {
                    (
                        job.order,
                        FlowField::with_crowd_clearance(
                            &job.map,
                            job.destination,
                            &job.load,
                            &job.crowd,
                            job.clearance,
                        ),
                    )
                })
                .collect();

            // fails only if the game is already gone
            let _ = sender.send(built);
        });

        self.navigation.batch = Some(FlowBatch {
            apply_tick: self.tick + APPLY_DELAY,
            input_hash,
            fields,
        });
    }

    /// Weight of the units on each tile, as seen by those carrying out `order`.
    /// Directions come from the order's previous field, which only changes on
    /// apply ticks, so the result is deterministic
    fn crowd_load(&mut self, order: OrderId, destination: SimVec2) -> Vec<u32> {
        let mut load = vec![0u32; self.map.tiles.get_tile_count()];
        let flow = self.navigation.flows.get(&order);
        let crowd = self.crowd;

        let reference_speed = self
            .navigation
            .orders
            .get(&order)
            .map_or(TEST_UNIT_SPEED, |o| TEST_UNIT_SPEED.max(o.pace));
        for (pos, vel, col, tasks) in self
            .entities
            .query_mut::<(&Position, &Velocity, &super::Collider, &Tasks)>()
        {
            if tasks.queue.contains(&order)
                && pos.0.distance_squared(destination) < GOAL_CALM_RADIUS * GOAL_CALM_RADIUS
            {
                continue;
            }

            if let Some(i) = self.map.tiles.position_to_index(pos.0) {
                let direction = (tasks.queue.front() != Some(&order)).then(|| {
                    // no field yet, or no path from here: assume a straight line
                    flow.and_then(|flow| flow.direction(pos.0))
                        .unwrap_or_else(|| (destination - pos.0).normalize_or_zero())
                });

                let relative_radius = div(col.radius, crate::example::TEST_UNIT_COLLIDER.radius);
                let weight = (SimScalar::strict_from_num(crowd.weight_at_speed(
                    direction,
                    vel.0,
                    reference_speed,
                )) * relative_radius
                    * relative_radius)
                    .round()
                    .to_num::<u32>();
                load[i] = load[i].checked_add(weight).expect("crowd load overflow");
            }
        }

        load
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_follows_relative_motion() {
        let weight = |speed: SimScalar| {
            CrowdParams::default().weight(Some(SimVec2::X), SimVec2::X * speed) / LOAD_SCALE
        };
        assert_eq!(weight(TEST_UNIT_SPEED), 1);
        assert_eq!(weight(s!(0)), 3);
        assert_eq!(weight(-TEST_UNIT_SPEED), 5);
        // shoved units are clamped to the full speed values
        assert_eq!(weight(s!(200)), 1);
        assert_eq!(weight(s!(-200)), 5);
        assert_eq!(
            CrowdParams::default().weight(Some(SimVec2::X), SimVec2::X * (TEST_UNIT_SPEED / s!(2))),
            LOAD_SCALE * 3 / 2
        );
    }

    #[test]
    fn own_group_is_judged_by_speed_alone() {
        let weight = |velocity| CrowdParams::default().weight(None, velocity);
        for direction in [SimVec2::X, -SimVec2::X, SimVec2::X.perp()] {
            assert_eq!(weight(direction * TEST_UNIT_SPEED), LOAD_SCALE);
        }
        assert_eq!(weight(SimVec2::X * s!(0)), 3 * LOAD_SCALE);
    }

    #[test]
    fn load_uses_the_direction_of_the_routed_order() {
        let mut game = Game::new(SimVec2::from_ints(640, 80));
        let team = game.spawn_team();
        let pos = SimVec2::from_ints(100, 40);
        let unit = game.spawn_unit(pos, super::super::TeamMember(team));
        let i = game.map.tiles.position_to_index(pos).unwrap();
        let goal = SimVec2::from_ints(600, 40);

        for (speed, expected) in [(TEST_UNIT_SPEED, 1), (-TEST_UNIT_SPEED, 5)] {
            game.entities.get::<&mut Velocity>(unit).unwrap().0 = SimVec2::X * speed;
            assert_eq!(game.crowd_load(0, goal)[i], expected * LOAD_SCALE);
        }

        // an existing field overrides the straight line to the destination
        let back = FlowField::new(
            &game.map,
            SimVec2::from_ints(20, 40),
            &vec![0; game.map.tiles.get_tile_count()],
        );
        game.navigation.flows.insert(0, back);
        assert_eq!(game.crowd_load(0, goal)[i], LOAD_SCALE);
    }

    #[test]
    fn prefers_the_gap_that_flows_along() {
        let mut map = Map::new(SimVec2::from_ints(320, 320));
        map.fill_rect(
            SimVec2::from_ints(160, 48),
            SimVec2::from_ints(176, 272),
            crate::map::Tile::Wall,
        );
        let along = CrowdParams::default().weight(Some(SimVec2::X), SimVec2::X * TEST_UNIT_SPEED);
        let against =
            CrowdParams::default().weight(Some(SimVec2::X), -SimVec2::X * TEST_UNIT_SPEED);

        // same number of units in both gaps, and the sides swapped to rule out tie breaks
        for (upper, lower, down) in [(along, against, false), (against, along, true)] {
            let mut load = vec![0; map.tiles.get_tile_count()];
            for (rows, weight) in [(0..6, upper), (34..40, lower)] {
                for y in rows {
                    for x in 18..24 {
                        load[map.tiles.tile_to_index(ivec2(x, y)).unwrap()] = weight;
                    }
                }
            }
            let flow = FlowField::new(&map, SimVec2::from_ints(300, 160), &load);
            let steer = flow.steer(SimVec2::from_ints(40, 160), s!(1.0));
            assert_eq!(steer.y > s!(0), down, "steered {steer}");
        }
    }
}
