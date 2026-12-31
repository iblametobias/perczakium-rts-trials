use crate::sim_math::*;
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
    /// Automatic economy routing is independent of military order IDs.
    pub(super) economy: Option<super::economy_flow::EconomicFlowKey>,
    pub(super) engaged: bool,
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
    pub(crate) radius: SimScalar,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Thrust(pub(crate) SimScalar);

#[derive(Default, Debug, Clone, Copy)]
pub struct Resistance(pub(crate) SimScalar);

/// Fixed-point unit heading and optional combat aim.
#[derive(Clone, Copy, Debug)]
pub struct Rotation { pub forward: SimVec2, pub(crate) aim: Option<SimVec2> }
impl Default for Rotation {
    fn default() -> Self { Self { forward: SimVec2::X, aim: None } }
}
impl Rotation {
    pub(crate) fn turn(&mut self, target: SimVec2) {
        let target = target.normalize_or_zero();
        if target == SimVec2::ZERO { return; }
        if self.forward.dot(target) >= crate::s!(0.9659) { self.forward = target; return; }
        let side = self.forward.perp();
        let sign = if side.dot(target) < crate::s!(0) { crate::s!(-1) } else { crate::s!(1) };
        self.forward = (self.forward * crate::s!(0.9659) + side * (sign * crate::s!(0.2588))).normalize_or_zero();
    }
}
