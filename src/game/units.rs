use crate::{s, sim_math::*};
use std::collections::VecDeque;

use super::OrderId;

pub struct Unit;

#[derive(hecs::Bundle)]
pub struct KineticBody {
    pub c_position: Position,
    pub p_position: PreviousPosition,
    pub c_velocity: Velocity,
    pub mass: Mass,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Position(pub SimVec2);
#[derive(Default, Debug, Clone, Copy)]
pub struct PreviousPosition(pub SimVec2);
#[derive(Default, Debug, Clone, Copy)]
pub struct Velocity(pub SimVec2);
#[derive(Default, Debug, Clone, Copy)]
pub struct Mass(pub SimScalar);

#[derive(Debug, Clone, Copy)]
pub struct TeamMember(pub hecs::Entity);

#[derive(Debug, Clone, Copy)]
pub struct Team;

/// What a unit has been told to do, oldest first
#[derive(Default, Debug, Clone)]
pub struct Tasks {
    pub(super) queue: VecDeque<OrderId>,
    /// The order being steered by. Lags behind while a new field is built
    pub(super) following: Option<OrderId>,
    /// Where to stand once the last order in the queue is carried out
    pub(super) post: Option<Post>,
}

impl Tasks {
    /// The post, if the unit is on its way to it or standing on it
    pub(super) fn active_post(&self) -> Option<&Post> {
        self.post
            .as_ref()
            .filter(|post| self.queue.len() == 1 && self.following == Some(post.order))
    }
}

/// A unit's slot in the formation of one order
#[derive(Debug, Clone, Copy)]
pub(super) struct Post {
    pub(super) order: OrderId,
    pub(super) position: SimVec2,
    pub(super) phase: PostPhase,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum PostPhase {
    /// Steering by the flow field
    #[default]
    Travel,
    /// Heading straight for the post
    Seek,
    /// Standing on it
    Hold,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Collider {
    pub(super) radius: SimScalar,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Thrust(pub(super) SimScalar);

#[derive(Default, Debug, Clone, Copy)]
pub struct Resistance(pub(super) SimScalar);

// Original acceleration law: -ln(1 - 0.95) / 0.5 = 2 ln(20).
// Precomputed decimal constant, quantized directly to Q48.16.
const TEST_UNIT_MASS: Mass = Mass(s!(1));
pub(super) const TEST_UNIT_SPEED: SimScalar = s!(20);
const TEST_UNIT_RESISTANCE: SimScalar = s!(5.99146454710798198687);
pub(super) const TEST_UNIT_COLLIDER: Collider = Collider { radius: s!(1.6) };

pub(super) fn test_unit_builder(pos: SimVec2, team: TeamMember) -> hecs::EntityBuilder {
    let mut builder = hecs::EntityBuilder::new();
    builder
        .add(Unit)
        .add_bundle(KineticBody {
            c_position: Position(pos),
            p_position: PreviousPosition(pos),
            c_velocity: Velocity::default(),
            mass: TEST_UNIT_MASS,
        })
        .add(TEST_UNIT_COLLIDER)
        .add(Tasks::default())
        .add_bundle((
            Thrust(TEST_UNIT_RESISTANCE.strict_mul(TEST_UNIT_SPEED)),
            Resistance(TEST_UNIT_RESISTANCE),
        ))
        .add(team);

    builder
}
