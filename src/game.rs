use std::time::Duration;

use macroquad::{color::{self, colors}, math::{Vec2}, shapes};

const SMALL_F32: f32 = 1e-2;

#[derive(Default)]
pub struct Game {
    pub entities:   hecs::World,
    map_border:     Vec2,
    update_number:  u32,
}

impl Game {
    pub fn new(map_border: Vec2) -> Self {
        Self {
            map_border,
            ..Default::default()
        }
    }

    pub fn update(&mut self, delta_time: Duration) {
        let dt = delta_time.as_secs_f32();

        for (pos, prev_pos, vel, prev_vel) in self.entities
            .query_mut::<(&Position, &mut PreviousPosition, &Velocity, &mut PreviousVelocity)>() {
            prev_pos.0 = pos.0;
            prev_vel.0 = vel.0;
        }

        // FORMATIONLESS UNITS

        let task_priority = 1f32;

        let avoidance_prediction_time = 2f32;
        let avoidance_margin = 3f32;
        let avoidance_view_range = 24f32;
        let avoidance_priority = 3f32;

        let arrival_radius = 40f32;

        for (this, pos, vel, m, f, col, spec, tm) in self.entities
            .query::<(hecs::Entity, &Position, &Velocity, &Mass, &mut Forces, &Collider, &Thrust, &TeamMember)>().iter() {
            let mut avoidance = Vec2::ZERO;

            for (other, pos_other, vel_other, m_other, col_other, _tm_other) in self.entities
                .query::<(hecs::Entity, &PreviousPosition, &PreviousVelocity, &Mass, &Collider, &TeamMember)>().iter() {
                if this == other { continue; }

                let rel_pos = pos_other.0 - pos.0;

                if rel_pos.length_squared() > avoidance_view_range.powi(2) { continue; }

                let rel_vel = vel_other.0 - vel.0;
                let rel_speed_sq = rel_vel.length_squared();

                let t = if rel_speed_sq > SMALL_F32 {
                    (-rel_pos.dot(rel_vel) / rel_speed_sq)
                    .clamp(0.0, avoidance_prediction_time)
                } else { 0.0 };

                let safe_distance = col.radius + col_other.radius + avoidance_margin;

                let future_offset = rel_pos + rel_vel * t;
                let future_dist = future_offset.length();

                if future_dist < safe_distance {
                    let strength = (1.0 - future_dist / safe_distance) / m.0 * m_other.0;
                    avoidance += -future_offset.normalize_or_zero() * strength;
                }
            }

            avoidance = avoidance.clamp_length_max(1.0);

            let mut q = self.entities.query_one::<&TeamTask>(tm.0);

            let task_direction = match q.get() {
                Err(_) => Vec2::ZERO,
                Ok( TeamTask { destination, _attack: _ } ) => {
                    let to_dest = *destination - pos.0;
                    (to_dest / arrival_radius).clamp_length_max(1.0)
                }
            };

            let movement = (
                task_direction * task_priority +
                avoidance * avoidance_priority
            ).clamp_length_max(1.0);

            f.0 += movement * spec.0;
        }

        for (pos, v, f, m, r) in self.entities
            .query_mut::<(&mut Position, &mut Velocity, &mut Forces, &Mass, &Resistance)>() {
            v.0 += (f.0 - v.0 * r.0) / m.0 * dt;
            f.0 = Vec2::ZERO;
            pos.0 += v.0 * dt;
        }

        for (pos, col) in self.entities
            .query_mut::<(&mut Position, &Collider)>() {
            let rr = Vec2::splat(col.radius);
            pos.0 = pos.0.clamp(rr, self.map_border - rr);
        }

        for _ in 0..2 {
            self.resolve_collisions();
        }

        self.update_number += 1;
    }

    pub fn render(&self) {
        for (&Position(Vec2 { x, y }), &Collider { radius }) in self
            .entities
            .query::<(&Position, &Collider)>()
            .without::<&TeamMember>()
            .iter()
        {
            shapes::draw_circle(x, y, radius, colors::WHITE);
        }

        for (&Position(Vec2 { x, y }), &Collider { radius }, team) in self
            .entities
            .query::<(&Position, &Collider, &TeamMember)>()
            .iter()
        {
            let color = self
                .entities
                .get::<&TeamColor>(team.0).unwrap().0;

            shapes::draw_circle(x, y, radius, color);
        }
    }

    pub fn spawn_team(&mut self, color: color::Color) -> hecs::Entity {
        self.entities.spawn((TeamColor(color), ))
    }

    pub fn spawn_unit(&mut self, pos: Vec2, team: TeamMember) -> hecs::Entity {
        self.entities.spawn(test_unit_builder(pos, team).build())
    }

    pub fn set_task(&mut self, destination: Vec2, team: hecs::Entity) {
        self.entities.insert_one(team,
            TeamTask {
                destination, _attack: false
            }
        ).unwrap();
    }

    pub fn unset_task(&mut self, team: hecs::Entity) {
        let _ = self.entities.remove_one::<TeamTask>(team);

    }

    fn resolve_collisions(&mut self) {
        for (this, Position(pos), Velocity(vel), col)
        in self.entities.query::<(hecs::Entity, &mut Position, &mut Velocity, &Collider)>().iter() {
            let mut push = Vec2::ZERO;
            let mut contacts = 0u32;

            for (other, &PreviousPosition(pos_other), col_other)
            in self.entities.query::<(hecs::Entity, &PreviousPosition, &Collider)>().iter() {
                if this == other { continue; }

                let min_distance = col.radius + col_other.radius;

                let delta = *pos - pos_other;
                let distance = delta.length();
                let direction = delta.normalize_or(
                    if this > other { Vec2::X } else { Vec2::NEG_X }
                );

                let penetration = min_distance - distance;

                if penetration <= 0.0 { continue; }

                let vn = vel.dot(direction);
                if vn < 0.0 {
                    *vel -= direction * vn;
                }
                let displacement = penetration * direction / 2.0;
                push += displacement;
                contacts += 1;
            }

            if contacts > 0 {
                *pos += push / contacts as f32;
            }
        }
    }

    /// True once every 5 updates
    fn _sparse_update(&self) -> bool {
        self.update_number % 5 == 0
    }

    /// True once every 20 updates
    fn _sparsererer_update(&self) -> bool {
        self.update_number % 20 == 0
    }
}

pub struct Unit;

#[derive(hecs::Bundle)]
pub struct KineticBody {
    pub c_position: Position,
    pub p_position: PreviousPosition,
    pub c_velocity: Velocity,
    pub p_velocity: PreviousVelocity,
    pub forces:     Forces,
    pub mass:       Mass,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Position(pub Vec2);
#[derive(Default, Debug, Clone, Copy)]
pub struct PreviousPosition(pub Vec2);

#[derive(Default, Debug, Clone, Copy)]
pub struct Velocity(pub Vec2);
#[derive(Default, Debug, Clone, Copy)]
pub struct PreviousVelocity(pub Vec2);

#[derive(Default, Debug, Clone, Copy)]
pub struct Forces(pub Vec2);

#[derive(Default, Debug, Clone, Copy)]
pub struct Mass(pub f32);

#[derive(Debug, Clone, Copy)]
pub struct TeamMember(pub hecs::Entity);

#[derive(Default, Debug, Clone, Copy)]
pub struct TeamColor(pub color::Color);

#[derive(Default, Debug, Clone, Copy)]
pub struct TeamTask {
    destination:    Vec2,
    _attack:         bool
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Collider {
    radius: f32
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Thrust(f32);

#[derive(Default, Debug, Clone, Copy)]
pub struct Resistance(f32);


const REACH_FRACTION: f32 = 0.95;

fn get_unit_movement_spec(
    acceleration_time:  f32,
    maximum_speed:      f32,
    mass:               Mass,
) -> (Thrust, Resistance) {
    let tau = acceleration_time / -(1.0 - REACH_FRACTION).ln();

    let resistance = mass.0 / tau;
    let thrust = resistance * maximum_speed;

    (Thrust(thrust), Resistance(resistance))
}

const TEST_UNIT_MASS: Mass = Mass(1.0);
const TEST_UNIT_SPEED: f32 = 30.0;
const TEST_UNIT_ACCELERATION_TIME: f32 = 1.0;
const TEST_UNIT_COLLIDER: Collider = Collider { radius: 3.0 };

fn test_unit_builder(pos: Vec2, team: TeamMember) -> hecs::EntityBuilder {
    let mut builder = hecs::EntityBuilder::new();
    builder
    .add(Unit)
    .add_bundle(KineticBody {
        c_position: Position(pos),
        p_position: PreviousPosition(pos),
        c_velocity: Velocity::default(),
        p_velocity: PreviousVelocity::default(),
        mass:       TEST_UNIT_MASS,
        forces:     Forces::default()
    })
    .add(TEST_UNIT_COLLIDER)
    .add_bundle(get_unit_movement_spec(
        TEST_UNIT_ACCELERATION_TIME,
        TEST_UNIT_SPEED,
        TEST_UNIT_MASS
    ))
    .add(team);

    builder
}
