use crate::sim_math::*;
use std::collections::VecDeque;

use super::OrderId;

pub struct Unit;

#[derive(Debug, Clone, Copy)]
pub struct VisionRange(pub SimScalar);

/// Stable unit identity, independent of weapons and research.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnitKind(pub u8);

#[allow(non_upper_case_globals)]
impl UnitKind {
    pub const Infantry: Self = Self(0);
    pub const Cannon: Self = Self(1);
    pub const Worker: Self = Self(2);
    pub const Scout: Self = Self(3);
    pub const Heavy: Self = Self(4);
    pub const Ranged: Self = Self(5);
    pub const ALL: [Self; 6] = [
        Self::Infantry,
        Self::Cannon,
        Self::Worker,
        Self::Scout,
        Self::Heavy,
        Self::Ranged,
    ];
    pub fn stats(self) -> &'static super::UnitStats {
        super::stats().unit(self).expect("unit kind")
    }
    fn movement(self) -> &'static super::MovementStats {
        self.stats().movement.as_ref().expect("mobile unit")
    }
    pub fn name(self) -> &'static str {
        &self.stats().display_name
    }
    pub fn radius(self) -> SimScalar {
        self.movement().radius
    }
    pub fn speed(self) -> SimScalar {
        self.movement().speed
    }
    pub fn vision_range(self) -> SimScalar {
        self.stats().vision
    }
    pub fn health(self) -> SimScalar {
        self.stats().hp
    }
    pub fn mass(self) -> SimScalar {
        self.movement().mass
    }
    pub fn weapons(self) -> super::Weapons {
        self.stats().weapons
    }
    pub(super) fn rank(self) -> u8 {
        self.movement().formation_rank
    }
}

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

/// What a unit has been told to do, oldest first
#[derive(Default, Debug, Clone)]
pub struct Tasks {
    /// Automatic economy routing is independent of military order IDs.
    pub(super) economy: Option<super::economy_flow::EconomicFlowKey>,
    pub(super) engaged: bool,
    /// A target acquired for the current attack order, independent of its destination.
    pub(super) combat_target: Option<hecs::Entity>,
    /// Direct pursuit steering from the previous combat tick.
    pub(super) pursuit: Option<SimVec2>,
    pub(super) hold: Option<SimVec2>,
    pub(super) patrol: bool,
    pub(super) patrol_start: Option<OrderId>,
    pub(super) queue: VecDeque<OrderId>,
    /// The order being steered by. Lags behind while a new field is built
    pub(super) following: Option<OrderId>,
    /// Where to stand once the last order in the queue is carried out
    pub(super) post: Option<Post>,
}

impl Tasks {
    pub(super) fn clear_combat(&mut self) {
        self.engaged = false;
        self.combat_target = None;
        self.pursuit = None;
    }

    /// The post, if the unit is on its way to it or standing on it
    pub(super) fn active_post(&self) -> Option<&Post> {
        self.post.as_ref().filter(|post| {
            self.combat_target.is_none()
                && self.queue.len() == 1
                && self.following == Some(post.order)
        })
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
pub struct Rotation {
    pub forward: SimVec2,
    pub(crate) aim: Option<SimVec2>,
}
impl Default for Rotation {
    fn default() -> Self {
        Self {
            forward: SimVec2::X,
            aim: None,
        }
    }
}
impl Rotation {
    pub(crate) fn turn(&mut self, target: SimVec2) {
        let target = target.normalize_or_zero();
        if target == SimVec2::ZERO {
            return;
        }
        if self.forward.dot(target) >= crate::s!(0.9659) {
            self.forward = target;
            return;
        }
        let side = self.forward.perp();
        let sign = if side.dot(target) < crate::s!(0) {
            crate::s!(-1)
        } else {
            crate::s!(1)
        };
        self.forward = (self.forward * crate::s!(0.9659) + side * (sign * crate::s!(0.2588)))
            .normalize_or_zero();
    }
}
