use crate::{s, sim_math::*};

use crate::{
    map::Map,
    spatial_index::{SpatialIndex, SpatiallyIndexable},
};

use crate::example::TEST_UNIT_COLLIDER;

use super::{
    Collider, Game, Mass, OrderId, Position, PreviousPosition, Resistance, Tasks, Thrust, Velocity,
    orders::Order,
    units::{Post, PostPhase},
};

pub(super) const GRID_CELL_SIZE: SimScalar = s!(16.0);

const COLLISION_ITERATIONS: usize = 4;
const MAX_SOLVER_DRIFT: SimScalar = s!(2.0);
const _: () = assert!(
    GRID_CELL_SIZE.to_bits()
        >= 4 * TEST_UNIT_COLLIDER.radius.to_bits() + 2 * MAX_SOLVER_DRIFT.to_bits()
);

const TASK_PRIORITY: SimScalar = s!(1.0);

const BLOCK_REACH: SimScalar = s!(2.0);
const BLOCK_CONE: SimScalar = s!(0.5);
const BLOCK_SPEED_FRACTION: SimScalar = s!(0.8);
const BLOCKED_BACKOFF: SimScalar = s!(0.2);

const ARRIVAL_RADIUS: SimScalar = s!(128.0);

const AVOID_PRIORITY: SimScalar = s!(3.0);
const AVOID_PREDICTION_TIME: SimScalar = s!(0.5);
pub(super) const AVOID_MARGIN: SimScalar = s!(0.8);
const AVOID_VIEW_RANGE: SimScalar = s!(8.0);

/// Units heading for a post slow down within this distance of it
const POST_SLOW_RADIUS: SimScalar = s!(16.0);
/// A unit starts holding this close to its post, and only goes back to it once
/// pushed further than `POST_LEAVE`
const POST_ARRIVE: SimScalar = s!(1.5);
const POST_LEAVE: SimScalar = s!(2.5);
/// This close to its post a unit stops dodging others that are also nearly in
/// place, and drives straight in
const POST_DOCK_RADIUS: SimScalar = s!(4.5);
const POST_DOCK_CLOSENESS: SimScalar = s!(0.5);
/// Docking speed is the remaining distance times this, within these limits
const POST_DOCK_GAIN: SimScalar = s!(4.0);
const POST_DOCK_MIN_SPEED: SimScalar = s!(2.0);
const POST_DOCK_MAX_SPEED: SimScalar = s!(10.0);
/// Docking changes velocity gradually, so units don't jerk into motion
const POST_DOCK_ACCEL: SimScalar = s!(40.0);
/// Units of one formation avoid each other less the closer the other one is to
/// its post, from fully at this distance
const POST_NEAR: SimScalar = s!(9.0);
/// down to this much for one that is standing on it
const POST_AVOIDANCE: SimScalar = s!(0.1);

/// The formation the unit belongs to, and how far into its place it is, from
/// zero at `POST_NEAR` or further to one on the post
fn settling(position: SimVec2, tasks: &Tasks) -> Option<(OrderId, SimScalar)> {
    tasks.active_post().map(|post| {
        // no square root for the units that are nowhere near
        let distance = position.distance_squared(post.position);
        let closeness = if distance >= POST_NEAR * POST_NEAR {
            s!(0)
        } else {
            s!(1.0).strict_sub(div(sqrt(distance), POST_NEAR))
        };
        (post.order, closeness)
    })
}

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
        let grid = &self.physics.spacial_grid;
        let flows = &self.navigation.flows;
        let economic = &self.navigation.economic;
        let deposits = &self.economy_state.deposits;
        let world = &self.entities;
        let orders = &self.navigation.orders;
        let map = &self.map;

        use rayon::prelude::*;

        self.entities
            .query::<(
                hecs::Entity,
                &mut Position,
                &mut Velocity,
                &Mass,
                &Thrust,
                &Resistance,
                &Collider,
                &mut Tasks,
                &mut super::Rotation,
            )>()
            .iter_batched(256)
            .par_bridge()
            .for_each(|batch| {
                for (this, pos, vel, mass, thrust, drag, col, tasks, rotation) in batch {
                    let terrain_drag = if map.tiles.get(map.tiles.position_to_tile(pos.0))
                        == Some(&crate::map::Tile::Pond)
                    {
                        s!(10)
                    } else {
                        s!(1)
                    };
                    let group = tasks.active_post().map(|post| post.order);
                    if let Some(active) = tasks.active_post().copied()
                        && let Some(post) = &mut tasks.post
                    {
                        post.phase =
                            next_phase(active, pos.0, col.radius, &orders[&active.order], map);
                    }

                    let flow = tasks.following.and_then(|id| flows.get(&id));
                    let post = tasks.active_post();
                    let task = match post {
                        _ if tasks.engaged => SimVec2::ZERO,
                        _ if tasks.pursuit.is_some() => tasks.pursuit.unwrap(),
                        _ if tasks.hold.is_some() => {
                            let target = tasks.hold.unwrap();
                            if pos.0.distance_squared(target) <= s!(0.25) {
                                SimVec2::ZERO
                            } else if map.can_pass(pos.0, target, col.radius) {
                                ((target - pos.0) / POST_SLOW_RADIUS).clamp_length_max(s!(1))
                            } else {
                                SimVec2::ZERO
                            }
                        }
                        _ if tasks.economy.is_some() => economic.steer(
                            tasks.economy.unwrap(),
                            map,
                            pos.0,
                            col.radius,
                            deposits,
                            world,
                        ),
                        Some(post) if post.phase == PostPhase::Hold => SimVec2::ZERO,
                        Some(post) if post.phase == PostPhase::Seek => {
                            ((post.position - pos.0) / POST_SLOW_RADIUS).clamp_length_max(s!(1.0))
                        }
                        _ => flow.map_or(SimVec2::ZERO, |flow| {
                            // no slowing down for a waypoint the unit is about to
                            // leave, and little before turning off to a post
                            let onwards = tasks
                                .queue
                                .get(1)
                                .is_some_and(|next| flows.contains_key(next));
                            let slow = if onwards {
                                s!(1.0)
                            } else if post.is_some() {
                                POST_SLOW_RADIUS
                            } else {
                                ARRIVAL_RADIUS
                            };
                            flow.steer(pos.0, slow)
                        }),
                    };

                    let docking = !tasks.engaged
                        && post.is_some_and(|post| {
                            post.phase != PostPhase::Travel
                                && pos.0.distance_squared(post.position)
                                    <= POST_DOCK_RADIUS * POST_DOCK_RADIUS
                        });

                    let (avoid, blockers) = avoidance(
                        grid,
                        this,
                        pos.0,
                        vel.0,
                        col.radius,
                        mass.0,
                        task.normalize_or_zero(),
                        div(thrust.0, drag.0),
                        group,
                        docking,
                        tasks.combat_target,
                    );

                    if let Some(post) = post
                        && docking
                        && avoid == SimVec2::ZERO
                    {
                        let offset = post.position - pos.0;
                        if offset == SimVec2::ZERO {
                            vel.0 = SimVec2::ZERO;
                            continue;
                        }
                        let distance = offset.length();
                        let speed = distance
                            .strict_mul(POST_DOCK_GAIN)
                            .clamp(POST_DOCK_MIN_SPEED, POST_DOCK_MAX_SPEED)
                            / terrain_drag;
                        let heading = offset.normalize_or_zero();
                        rotation.turn(offset);
                        // Docking is a precise manoeuvre: turn in place before driving.
                        if rotation.forward != heading && rotation.forward.dot(heading) < s!(0.999)
                        {
                            vel.0 = SimVec2::ZERO;
                            continue;
                        }
                        let current = vel.0.dot(rotation.forward).max(s!(0));
                        let speed = current
                            + (speed - current).clamp(-POST_DOCK_ACCEL * dt, POST_DOCK_ACCEL * dt);
                        if distance <= speed * dt {
                            pos.0 = post.position;
                            vel.0 = SimVec2::ZERO;
                        } else {
                            vel.0 = rotation.forward * speed;
                            pos.0 += vel.0 * dt;
                        }
                        continue;
                    }

                    let speed = div(thrust.0, drag.0);
                    let pace = if tasks.combat_target.is_some() {
                        speed
                    } else {
                        tasks
                            .following
                            .and_then(|id| orders.get(&id))
                            .map_or(speed, |o| o.pace.min(speed))
                    };
                    let task = task * div(pace, speed)
                        / s!(1.0).strict_add(
                            BLOCKED_BACKOFF.strict_mul(SimScalar::strict_from_num(blockers)),
                        );

                    let steer =
                        (task * TASK_PRIORITY + avoid * AVOID_PRIORITY).clamp_length_max(s!(1.0));
                    rotation.turn(rotation.aim.unwrap_or(steer));
                    let drive = rotation.forward * steer.dot(rotation.forward).max(s!(0));
                    vel.0 = rotation.forward * vel.0.dot(rotation.forward).max(s!(0));
                    if terrain_drag > s!(1) {
                        // Implicit drag avoids oscillation when resistance is tenfold.
                        let decay = s!(1) + drag.0 * terrain_drag / mass.0 * dt;
                        vel.0 = (vel.0 + drive * thrust.0 / mass.0 * dt) / decay;
                        vel.0 = vel.0.clamp_length_max(speed / terrain_drag);
                    } else {
                        let force = drive * thrust.0 - vel.0 * drag.0;
                        vel.0 += force / mass.0 * dt;
                    }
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
        self.physics.pairs.clear();
        let values = self.physics.spacial_grid.values();
        let pairs = &mut self.physics.pairs;
        self.physics.spacial_grid.for_each_pair(|i, j| {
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
            let values = self.physics.spacial_grid.values_mut();
            for (i, j) in self
                .physics
                .pairs
                .iter()
                .map(|&(i, j)| (i as usize, j as usize))
            {
                let (l, r) = values.split_at_mut(j);
                Self::solve_pair(&mut l[i], &mut r[0]);
            }

            for (b, home) in self.physics.spacial_grid.values_with_home_mut() {
                let p = home + (b.position - home).clamp_length_max(MAX_SOLVER_DRIFT);
                let r = SimVec2::splat(b.radius);
                b.position = self.map.collide(p, b.radius).clamp(r, self.map_border - r);
            }
        }

        for b in self.physics.spacial_grid.values() {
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
        self.physics.spacial_grid.rebuild(bodies);
    }
}

/// Hysteresis on both the line to the post and the distance from it
fn next_phase(
    post: Post,
    position: SimVec2,
    radius: SimScalar,
    order: &Order,
    map: &Map,
) -> PostPhase {
    let distance = position.distance_squared(post.position);
    // setting off takes room for the whole unit, giving up only the loss of
    // sight, so the two don't alternate at a corner
    let phase = match post.phase {
        PostPhase::Travel
            if position.distance_squared(order.anchor)
                <= order.seek_radius.strict_mul(order.seek_radius)
                && map.can_pass(position, post.position, radius) =>
        {
            PostPhase::Seek
        }
        PostPhase::Travel => return PostPhase::Travel,
        _ if !map.can_see(position, post.position) => return PostPhase::Travel,
        phase => phase,
    };

    match phase {
        PostPhase::Seek if distance <= POST_ARRIVE * POST_ARRIVE => PostPhase::Hold,
        PostPhase::Hold if distance > POST_LEAVE * POST_LEAVE => PostPhase::Seek,
        phase => phase,
    }
}

fn avoidance(
    grid: &SpatialIndex<Body>,
    this: hecs::Entity,
    pos: SimVec2,
    vel: SimVec2,
    radius: SimScalar,
    mass: SimScalar,
    task_dir: SimVec2,
    max_speed: SimScalar,
    group: Option<OrderId>,
    docking: bool,
    combat_target: Option<hecs::Entity>,
) -> (SimVec2, u32) {
    let mut sum = SimVec2::ZERO;
    let mut blockers = 0u32;

    grid.for_each_near(pos, AVOID_VIEW_RANGE, |other| {
        if other.entity == this || combat_target == Some(other.entity) {
            return;
        }

        let rel_pos = other.position - pos;
        let dist_sq = rel_pos.length_squared();
        if dist_sq > AVOID_VIEW_RANGE * AVOID_VIEW_RANGE {
            return;
        }

        // neighbours in the same formation are meant to be close, and the more
        // settled one is the less the others have to steer around it
        let settled = match other.group {
            Some((order, closeness)) if group == Some(order) => closeness,
            _ => s!(0),
        };
        let neighbour = settled > s!(0);
        if docking && settled >= POST_DOCK_CLOSENESS {
            return;
        }

        let reach = BLOCK_REACH.strict_mul(radius.strict_add(other.radius));
        if !neighbour
            && dist_sq < reach.strict_mul(reach)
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
            let strength = strength
                .strict_mul(s!(1.0).strict_sub(s!(1.0).strict_sub(POST_AVOIDANCE) * settled));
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
    pub tasks: Option<&'a Tasks>,
}

#[derive(Clone, Copy)]
pub struct Body {
    pub position: SimVec2,
    pub velocity: SimVec2,
    pub radius: SimScalar,
    pub mass: SimScalar,
    pub entity: hecs::Entity,
    /// The formation the unit belongs to, and how settled into it it is
    pub group: Option<(OrderId, SimScalar)>,
}

impl SpatiallyIndexable for Body {
    fn position(&self) -> SimVec2 {
        self.position
    }

    const DUMMY: Self = Self {
        position: SimVec2::ZERO,
        velocity: SimVec2::ZERO,
        radius: s!(0.0),
        mass: s!(0.0),
        entity: hecs::Entity::DANGLING,
        group: None,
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
            group: q.tasks.and_then(|tasks| settling(q.position.0, tasks)),
        }
    }
}
