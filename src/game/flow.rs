use crate::{s, sim_math::*};
use std::{
    hash::{Hash, Hasher},
    sync::{Arc, mpsc},
    time::Duration,
};

use crate::map::{FlowField, Map};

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
const STUCK_SPEED: SimScalar = s!(5.0);
const STUCK_LOAD: u32 = 3;

/// Owns everything it reads, so it can run while the game moves on
struct FlowJob {
    order: OrderId,
    map: Arc<Map>,
    destination: SimVec2,
    load: Vec<u32>,
}

pub(super) struct FlowBatch {
    pub(super) apply_tick: usize,
    pub(super) input_hash: u64,
    pub(super) fields: mpsc::Receiver<Vec<(OrderId, FlowField)>>,
}

impl Game {
    /// Call after editing `map` directly
    pub fn rebuild_flow_fields(&mut self) {
        let orders: Vec<_> = self.orders.keys().copied().collect();
        for id in orders {
            self.request(id);
        }
    }

    /// Batches applied so far, and how many of them the main thread had to wait for
    pub fn flow_batch_stats(&self) -> (usize, usize) {
        (self.batches, self.waits)
    }

    fn request(&mut self, id: OrderId) {
        if !self.pending.contains(&id) {
            self.pending.push_back(id);
        }
    }

    /// Refreshes one order's field at a time, to spread the cost over ticks
    pub(super) fn repath(&mut self, active: &[OrderId]) {
        if active.is_empty() || self.tick % (REPATH_TICKS / active.len()).max(1) != 0 {
            return;
        }

        let id = active[self.repath_cursor % active.len()];
        self.repath_cursor += 1;
        self.request(id);
    }

    /// Applies the batch that is due, then submits pending orders if none is in flight
    pub(super) fn update_flow_fields(&mut self) {
        let due = self
            .batch
            .as_ref()
            .is_some_and(|b| b.apply_tick == self.tick);
        let submit = !self.pending.is_empty() && (due || self.batch.is_none());

        if !due && !submit {
            return;
        }

        self.measure("flow_fields", |g| {
            if due {
                g.apply_batch();
            }
            if submit {
                g.submit_batch();
            }
        });
    }

    fn apply_batch(&mut self) {
        let Some(batch) = self.batch.take() else {
            return;
        };

        let fields = batch.fields.try_recv().unwrap_or_else(|_| {
            self.waits += 1;
            // If update is running inside a Rayon pool, let its queued job
            // make progress even when the pool has only one worker.
            if rayon::current_thread_index().is_none() {
                batch.fields.recv().expect("flow field job died")
            } else {
                loop {
                    rayon::yield_now();
                    match batch.fields.recv_timeout(Duration::from_millis(1)) {
                        Ok(fields) => break fields,
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => panic!("flow field job died"),
                    }
                }
            }
        });
        self.batches += 1;

        for (id, flow) in fields {
            // the order may have been cancelled while its field was being built
            if self.orders.contains_key(&id) {
                self.flows.insert(id, flow);
            }
        }
    }

    fn submit_batch(&mut self) {
        use rayon::prelude::*;

        // units waiting for a first field go ahead of refreshes
        self.pending
            .make_contiguous()
            .sort_by_key(|id| self.flows.contains_key(id));
        let count = self.pending.len().min(MAX_BATCH);
        let ids: Vec<_> = self.pending.drain(..count).collect();

        let map = Arc::new(self.map.clone());
        let jobs: Vec<_> = ids
            .into_iter()
            .map(|id| {
                let destination = self.orders[&id].destination;

                FlowJob {
                    order: id,
                    map: map.clone(),
                    destination,
                    load: self.crowd_load(id, destination),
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
            (job.load.len() as u64).hash(&mut hash);
            for v in &job.load {
                v.hash(&mut hash);
            }
        }
        let input_hash = hash.finish();

        let (sender, fields) = mpsc::channel();
        rayon::spawn(move || {
            let built = jobs
                .into_par_iter()
                .map(|job| {
                    (
                        job.order,
                        FlowField::new(&job.map, job.destination, &job.load),
                    )
                })
                .collect();

            // fails only if the game is already gone
            let _ = sender.send(built);
        });

        self.batch = Some(FlowBatch {
            apply_tick: self.tick + APPLY_DELAY,
            input_hash,
            fields,
        });
    }

    /// Weight of the units on each tile, as seen by those carrying out `order`
    fn crowd_load(&mut self, order: OrderId, destination: SimVec2) -> Vec<u32> {
        let mut load = vec![0u32; self.map.tiles.get_tile_count()];

        for (pos, vel, tasks) in self.entities.query_mut::<(&Position, &Velocity, &Tasks)>() {
            if tasks.queue.contains(&order)
                && pos.0.distance_squared(destination) < GOAL_CALM_RADIUS * GOAL_CALM_RADIUS
            {
                continue;
            }

            if let Some(i) = self.map.tiles.position_to_index(pos.0) {
                load[i] = load[i]
                    .checked_add(if vel.0.length_squared() < STUCK_SPEED * STUCK_SPEED {
                        STUCK_LOAD
                    } else {
                        1
                    })
                    .expect("crowd load overflow");
            }
        }

        load
    }
}
