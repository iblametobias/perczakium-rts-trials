use std::collections::VecDeque;

use macroquad::{color, math::Vec2};

use super::OrderId;

pub struct Unit;

#[derive(hecs::Bundle)]
pub struct KineticBody {
    pub c_position: Position,
    pub p_position: PreviousPosition,
    pub c_velocity: Velocity,
    pub mass:       Mass,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Position(pub Vec2);
#[derive(Default, Debug, Clone, Copy)]
pub struct PreviousPosition(pub Vec2);
#[derive(Default, Debug, Clone, Copy)]
pub struct Velocity(pub Vec2);
#[derive(Default, Debug, Clone, Copy)]
pub struct Mass(pub f32);

#[derive(Debug, Clone, Copy)]
pub struct TeamMember(pub hecs::Entity);

#[derive(Default, Debug, Clone, Copy)]
pub struct TeamColor(pub color::Color);

/// What a unit has been told to do, oldest first
#[derive(Default, Debug, Clone)]
pub struct Tasks {
    pub(super) queue:     VecDeque<OrderId>,
    /// The order being steered by. Lags behind while a new field is built
    pub(super) following: Option<OrderId>,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Collider {
    pub(super) radius: f32,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Thrust(pub(super) f32);

#[derive(Default, Debug, Clone, Copy)]
pub struct Resistance(pub(super) f32);


const REACH_FRACTION: f32 = 0.95;

fn get_unit_movement_spec(
    acceleration_time: f32,
    maximum_speed:     f32,
    mass:              Mass,
) -> (Thrust, Resistance) {
    let tau = acceleration_time / -(1.0 - REACH_FRACTION).ln();

    let resistance = mass.0 / tau;
    let thrust = resistance * maximum_speed;

    (Thrust(thrust), Resistance(resistance))
}

const TEST_UNIT_MASS: Mass = Mass(1.0);
const TEST_UNIT_SPEED: f32 = 20.0;
const TEST_UNIT_ACCELERATION_TIME: f32 = 0.5;
pub(super) const TEST_UNIT_COLLIDER: Collider = Collider { radius: 1.6 };

pub(super) fn test_unit_builder(pos: Vec2, team: TeamMember) -> hecs::EntityBuilder {
    let mut builder = hecs::EntityBuilder::new();
    builder
        .add(Unit)
        .add_bundle(KineticBody {
            c_position: Position(pos),
            p_position: PreviousPosition(pos),
            c_velocity: Velocity::default(),
            mass:       TEST_UNIT_MASS,
        })
        .add(TEST_UNIT_COLLIDER)
        .add(Tasks::default())
        .add_bundle(get_unit_movement_spec(
            TEST_UNIT_ACCELERATION_TIME,
            TEST_UNIT_SPEED,
            TEST_UNIT_MASS,
        ))
        .add(team);

    builder
}
