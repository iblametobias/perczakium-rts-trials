use crate::{s, sim_math::*};

use crate::spatial_index::{SpacialIndex, SpacialyIndexable};

use super::{
    Collider, Game, Mass, Position, PreviousPosition, Resistance, Tasks, Thrust, Velocity,
    units::TEST_UNIT_COLLIDER,
};

pub(super) const GRID_CELL_SIZE: SimScalar = s!(8.0);

const COLLISION_ITERATIONS: usize = 4;
const MAX_SOLVER_DRIFT: SimScalar = s!(2.0);
const _: () = assert!(
    GRID_CELL_SIZE.to_bits()
        >= 2 * TEST_UNIT_COLLIDER.radius.to_bits() + 2 * MAX_SOLVER_DRIFT.to_bits()
);

const TASK_PRIORITY: SimScalar = s!(1.0);

const BLOCK_REACH: SimScalar = s!(2.0);
const BLOCK_CONE: SimScalar = s!(0.5);
const BLOCK_SPEED_FRACTION: SimScalar = s!(0.8);
const BLOCKED_BACKOFF: SimScalar = s!(0.2);

const ARRIVAL_RADIUS: SimScalar = s!(128.0);

const AVOID_PRIORITY: SimScalar = s!(3.0);
const AVOID_PREDICTION_TIME: SimScalar = s!(0.5);
const AVOID_MARGIN: SimScalar = s!(0.8);
const AVOID_VIEW_RANGE: SimScalar = s!(8.0);

impl Game {
    pub(super) fn store_previous_positions(&mut self) {
        for (pos, prev) in self
            .entities
            .query_mut::<(&Position, &mut PreviousPosition)>()
        {
            prev.0 = pos.0;
        }
    }

    pub(super) fn steer_and_integrate(&mut self, dt: SimScalar) {
        let grid = &self.spacial_grid;
        let flows = &self.flows;

        use rayon::prelude::*;

        self.entities
            .query_mut::<(
                hecs::Entity,
                &mut Position,
                &mut Velocity,
                &Mass,
                &Thrust,
                &Resistance,
                &Collider,
                &Tasks,
            )>()
            .into_iter_batched(256)
            .par_bridge()
            .for_each(|batch| {
                for (this, pos, vel, mass, thrust, drag, col, tasks) in batch {
                    let task = tasks.following.and_then(|id| flows.get(&id)).map_or(
                        SimVec2::ZERO,
                        |flow| {
                            // no slowing down for a waypoint the unit is about to leave
                            let onwards = tasks
                                .queue
                                .get(1)
                                .is_some_and(|next| flows.contains_key(next));
                            flow.steer(pos.0, if onwards { s!(1.0) } else { ARRIVAL_RADIUS })
                        },
                    );

                    let (avoid, blockers) = avoidance(
                        grid,
                        this,
                        pos.0,
                        vel.0,
                        col.radius,
                        mass.0,
                        task.normalize_or_zero(),
                        div(thrust.0, drag.0),
                    );

                    let task = task
                        / s!(1.0).strict_add(
                            BLOCKED_BACKOFF.strict_mul(SimScalar::strict_from_num(blockers)),
                        );

                    let steer =
                        (task * TASK_PRIORITY + avoid * AVOID_PRIORITY).clamp_length_max(s!(1.0));
                    let force = steer * thrust.0 - vel.0 * drag.0;

                    vel.0 += force / mass.0 * dt;
                    pos.0 += vel.0 * dt;
                }
            });
    }

    fn solve_pair(a: &mut Body, b: &mut Body) {
        let delta = a.position - b.position;
        let min = a.radius.strict_add(b.radius);
        let d2 = delta.length_squared();
        if d2 >= min.strict_mul(min) {
            return;
        }

        let d = delta.length();
        let n = if d > s!(0) { delta / d } else { SimVec2::X };
        let wa = div(b.mass, a.mass.strict_add(b.mass));
        let pen = min.strict_sub(d);

        a.position += n * pen * wa;
        b.position -= n * pen * (s!(1.0).strict_sub(wa));

        let closing = (a.velocity - b.velocity).dot(n);
        if closing < s!(0.0) {
            a.velocity -= n * closing * wa;
            b.velocity += n * closing * (s!(1.0).strict_sub(wa));
        }
    }

    pub(super) fn resolve_collisions(&mut self) {
        self.pairs.clear();
        let values = self.spacial_grid.values();
        let pairs = &mut self.pairs;
        self.spacial_grid.for_each_pair(|i, j| {
            let (a, b) = (&values[i], &values[j]);
            let reach = a
                .radius
                .strict_add(b.radius)
                .strict_add(s!(2).strict_mul(MAX_SOLVER_DRIFT));
            if a.position.distance_squared(b.position) < reach.strict_mul(reach) {
                pairs.push((
                    u32::try_from(i).expect("body index overflow"),
                    u32::try_from(j).expect("body index overflow"),
                ));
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
                let r = SimVec2::splat(b.radius);
                b.position = self.map.collide(p, b.radius).clamp(r, self.map_border - r);
            }
        }

        for b in self.spacial_grid.values() {
            if let Ok((pos, vel)) = self
                .entities
                .query_one_mut::<(&mut Position, &mut Velocity)>(b.entity)
            {
                pos.0 = b.position;
                vel.0 = b.velocity;
            }
        }
    }

    pub(super) fn clamp_to_map(&mut self) {
        let border = self.map_border;
        let map = &self.map;
        for (pos, vel, col) in self
            .entities
            .query_mut::<(&mut Position, &mut Velocity, &Collider)>()
        {
            let r = SimVec2::splat(col.radius);
            let free = map.collide(pos.0, col.radius);

            // drop the velocity pointing into the wall, so units slide along it
            let normal = (free - pos.0).normalize_or_zero();
            vel.0 -= normal * vel.0.dot(normal).min(s!(0.0));

            pos.0 = free.clamp(r, border - r);
        }
    }

    pub(super) fn rebuild_spacial_grid(&mut self) {
        let mut bodies: Vec<_> = self
            .entities
            .query_mut::<BodyQuery>()
            .into_iter()
            .map(Body::from)
            .collect();
        // Stable entity order fixes neighbour traversal and collision pair order.
        bodies.sort_unstable_by_key(|body| body.entity);
        self.spacial_grid.rebuild(bodies);
    }
}

fn avoidance(
    grid: &SpacialIndex<Body>,
    this: hecs::Entity,
    pos: SimVec2,
    vel: SimVec2,
    radius: SimScalar,
    mass: SimScalar,
    task_dir: SimVec2,
    max_speed: SimScalar,
) -> (SimVec2, u32) {
    let mut sum = SimVec2::ZERO;
    let mut blockers = 0u32;

    grid.for_each_near(pos, AVOID_VIEW_RANGE, |other| {
        if other.entity == this {
            return;
        }

        let rel_pos = other.position - pos;
        let dist_sq = rel_pos.length_squared();
        if dist_sq > AVOID_VIEW_RANGE * AVOID_VIEW_RANGE {
            return;
        }

        let reach = BLOCK_REACH.strict_mul(radius.strict_add(other.radius));
        if dist_sq < reach.strict_mul(reach)
            && other.velocity.dot(task_dir) < BLOCK_SPEED_FRACTION.strict_mul(max_speed)
            && rel_pos.dot(task_dir) > BLOCK_CONE.strict_mul(sqrt(dist_sq))
        {
            blockers += 1;
        }

        let rel_vel = other.velocity - vel;
        let rel_speed_sq = rel_vel.length_squared();

        let t = if rel_speed_sq > s!(1e-3) {
            div(-rel_pos.dot(rel_vel), rel_speed_sq).clamp(s!(0.0), AVOID_PREDICTION_TIME)
        } else {
            s!(0.0)
        };

        let safe_distance = radius.strict_add(other.radius).strict_add(AVOID_MARGIN);
        let future_offset = rel_pos + rel_vel * t;
        if future_offset.length_squared() > safe_distance.strict_mul(safe_distance) {
            return;
        }
        let future_dist = future_offset.length();

        if future_dist < safe_distance {
            let strength = div(
                (s!(1.0).strict_sub(div(future_dist, safe_distance))).strict_mul(other.mass),
                mass,
            );
            if future_offset != SimVec2::ZERO {
                sum -= (future_offset / future_dist) * strength;
            }
        }
    });

    (sum.clamp_length_max(s!(1.0)), blockers)
}

#[derive(hecs::Query)]
pub struct BodyQuery<'a> {
    pub position: &'a Position,
    pub velocity: &'a Velocity,
    pub collider: &'a Collider,
    pub mass: &'a Mass,
    pub entity: hecs::Entity,
}

#[derive(Clone, Copy)]
pub struct Body {
    pub position: SimVec2,
    pub velocity: SimVec2,
    pub radius: SimScalar,
    pub mass: SimScalar,
    pub entity: hecs::Entity,
}

impl SpacialyIndexable for Body {
    fn position(&self) -> SimVec2 {
        self.position
    }

    const DUMMY: Self = Self {
        position: SimVec2::ZERO,
        velocity: SimVec2::ZERO,
        radius: s!(0.0),
        mass: s!(0.0),
        entity: hecs::Entity::DANGLING,
    };
}

impl<'a> From<BodyQuery<'a>> for Body {
    fn from(q: BodyQuery<'a>) -> Self {
        Self {
            position: q.position.0,
            velocity: q.velocity.0,
            radius: q.collider.radius,
            mass: q.mass.0,
            entity: q.entity,
        }
    }
}
