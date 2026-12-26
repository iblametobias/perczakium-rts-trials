use macroquad::math::Vec2;

use crate::spatial_index::{SpacialIndex, SpacialyIndexable};

use super::{Collider, Game, Mass, Position, PreviousPosition, Resistance, Tasks, Thrust, Velocity, units::TEST_UNIT_COLLIDER};

pub(super) const GRID_CELL_SIZE: f32 = 8.0;

const COLLISION_ITERATIONS: usize = 4;
const MAX_SOLVER_DRIFT: f32 = 2.0;
const _: () =
    assert!(GRID_CELL_SIZE >= 2.0 * TEST_UNIT_COLLIDER.radius + 2.0 * MAX_SOLVER_DRIFT);

const TASK_PRIORITY: f32 = 1.0;

const BLOCK_REACH: f32 = 2.0;
const BLOCK_CONE: f32 = 0.5;
const BLOCK_SPEED_FRACTION: f32 = 0.8;
const BLOCKED_BACKOFF: f32 = 0.2;

const ARRIVAL_RADIUS: f32 = 128.0;

const AVOID_PRIORITY: f32 = 3.0;
const AVOID_PREDICTION_TIME: f32 = 0.5;
const AVOID_MARGIN: f32 = 0.8;
const AVOID_VIEW_RANGE: f32 = 8.0;

impl Game {
    pub(super) fn store_previous_positions(&mut self) {
        for (pos, prev) in self.entities.query_mut::<(&Position, &mut PreviousPosition)>() {
            prev.0 = pos.0;
        }
    }

    pub(super) fn steer_and_integrate(&mut self, dt: f32) {
        let grid = &self.spacial_grid;
        let flows = &self.flows;

        use rayon::prelude::*;

        self.entities.query_mut::<(
            hecs::Entity,
            &mut Position,
            &mut Velocity,
            &Mass,
            &Thrust,
            &Resistance,
            &Collider,
            &Tasks,
        )>().into_iter_batched(256)
            .par_bridge()
            .for_each(|batch|
                for (this, pos, vel, mass, thrust, drag, col, tasks) in batch {
                let task = tasks.following
                    .and_then(|id| flows.get(&id))
                    .map_or(Vec2::ZERO, |flow| {
                        // no slowing down for a waypoint the unit is about to leave
                        let onwards = tasks.queue.get(1).is_some_and(|next| flows.contains_key(next));
                        flow.steer(pos.0, if onwards { 1.0 } else { ARRIVAL_RADIUS })
                    });

                let (avoid, blockers) = avoidance(
                    grid, this, pos.0, vel.0, col.radius, mass.0,
                    task.normalize_or_zero(),
                    thrust.0 / drag.0,
                );

                let task = task / (1.0 + BLOCKED_BACKOFF * blockers as f32);

                let steer = (task * TASK_PRIORITY + avoid * AVOID_PRIORITY).clamp_length_max(1.0);
                let force = steer * thrust.0 - vel.0 * drag.0;

                vel.0 += force / mass.0 * dt;
                pos.0 += vel.0 * dt;
            },
        );
    }

    fn solve_pair(a: &mut Body, b: &mut Body) {
        let delta = a.position - b.position;
        let min = a.radius + b.radius;
        let d2 = delta.length_squared();
        if d2 >= min * min { return; }

        let d = d2.sqrt();
        let n = if d > 1e-6 { delta / d } else { Vec2::X };
        let wa = b.mass / (a.mass + b.mass);
        let pen = min - d;

        a.position += n * pen * wa;
        b.position -= n * pen * (1.0 - wa);

        let closing = (a.velocity - b.velocity).dot(n);
        if closing < 0.0 {
            a.velocity -= n * closing * wa;
            b.velocity += n * closing * (1.0 - wa);
        }
    }

    pub(super) fn resolve_collisions(&mut self) {
        self.pairs.clear();
        let values = self.spacial_grid.values();
        let pairs = &mut self.pairs;
        self.spacial_grid.for_each_pair(|i, j| {
            let (a, b) = (&values[i], &values[j]);
            let reach = a.radius + b.radius + 2.0 * MAX_SOLVER_DRIFT;
            if a.position.distance_squared(b.position) < reach * reach {
                pairs.push((i as u32, j as u32));
            }
        });

        for _ in 0..COLLISION_ITERATIONS {
            let values = self.spacial_grid.values_mut();
            for (i, j) in self.pairs.iter().map(|&(i, j)| (i as usize, j as usize)) {
                let (l, r) = values.split_at_mut(j);
                Self::solve_pair(&mut l[i], &mut r[0]);
            }

            for (b, home) in self.spacial_grid.values_with_home_mut() {
                let p = home + (b.position - home).clamp_length_max(MAX_SOLVER_DRIFT);
                let r = Vec2::splat(b.radius);
                b.position = self.map.collide(p, b.radius).clamp(r, self.map_border - r);
            }
        }

        for b in self.spacial_grid.values() {
            if let Ok((pos, vel)) =
                self.entities.query_one_mut::<(&mut Position, &mut Velocity)>(b.entity)
            {
                pos.0 = b.position;
                vel.0 = b.velocity;
            }
        }
    }

    pub(super) fn clamp_to_map(&mut self) {
        let border = self.map_border;
        let map = &self.map;
        for (pos, vel, col) in self.entities.query_mut::<(&mut Position, &mut Velocity, &Collider)>() {
            let r = Vec2::splat(col.radius);
            let free = map.collide(pos.0, col.radius);

            // drop the velocity pointing into the wall, so units slide along it
            let normal = (free - pos.0).normalize_or_zero();
            vel.0 -= normal * vel.0.dot(normal).min(0.0);

            pos.0 = free.clamp(r, border - r);
        }
    }

    pub(super) fn rebuild_spacial_grid(&mut self) {
        let mut bodies: Vec<_> = self.entities.query_mut::<BodyQuery>()
            .into_iter().map(Body::from).collect();
        // Stable entity order fixes neighbour traversal and collision pair order.
        bodies.sort_unstable_by_key(|body| body.entity);
        self.spacial_grid.rebuild(bodies);
    }
}

fn avoidance(
    grid:      &SpacialIndex<Body>,
    this:      hecs::Entity,
    pos:       Vec2,
    vel:       Vec2,
    radius:    f32,
    mass:      f32,
    task_dir:  Vec2,
    max_speed: f32,
) -> (Vec2, u32) {
    let mut sum = Vec2::ZERO;
    let mut blockers = 0u32;

    grid.for_each_near(pos, AVOID_VIEW_RANGE, |other| {
        if other.entity == this { return; }

        let rel_pos = other.position - pos;
        let dist_sq = rel_pos.length_squared();
        if dist_sq > AVOID_VIEW_RANGE * AVOID_VIEW_RANGE { return; }

        let reach = BLOCK_REACH * (radius + other.radius);
        if dist_sq < reach * reach
            && rel_pos.dot(task_dir) > BLOCK_CONE * dist_sq.sqrt()
            && other.velocity.dot(task_dir) < BLOCK_SPEED_FRACTION * max_speed
        {
            blockers += 1;
        }

        let rel_vel = other.velocity - vel;
        let rel_speed_sq = rel_vel.length_squared();


        let t = if rel_speed_sq > 1e-3 {
            (-rel_pos.dot(rel_vel) / rel_speed_sq).clamp(0.0, AVOID_PREDICTION_TIME)
        } else {
            0.0
        };

        let safe_distance = radius + other.radius + AVOID_MARGIN;
        let future_offset = rel_pos + rel_vel * t;
        let future_dist = future_offset.length();

        if future_dist < safe_distance {
            let strength = (1.0 - future_dist / safe_distance) * other.mass / mass;
            sum -= future_offset.normalize_or_zero() * strength;
        }
    });

    (sum.clamp_length_max(1.0), blockers)
}

#[derive(hecs::Query)]
pub struct BodyQuery<'a> {
    pub position: &'a Position,
    pub velocity: &'a Velocity,
    pub collider: &'a Collider,
    pub mass:     &'a Mass,
    pub entity:   hecs::Entity,
}

#[derive(Clone, Copy)]
pub struct Body {
    pub position: Vec2,
    pub velocity: Vec2,
    pub radius:   f32,
    pub mass:     f32,
    pub entity:   hecs::Entity,
}

impl SpacialyIndexable for Body {
    fn position(&self) -> Vec2 {
        self.position
    }

    const DUMMY: Self = Self {
        position: Vec2::ZERO,
        velocity: Vec2::ZERO,
        radius:   0.0,
        mass:     0.0,
        entity:   hecs::Entity::DANGLING,
    };
}

impl<'a> From<BodyQuery<'a>> for Body {
    fn from(q: BodyQuery<'a>) -> Self {
        Self {
            position: q.position.0,
            velocity: q.velocity.0,
            radius:   q.collider.radius,
            mass:     q.mass.0,
            entity:   q.entity,
        }
    }
}
