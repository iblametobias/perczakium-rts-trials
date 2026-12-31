use crate::sim_math::*;
use std::collections::VecDeque;

use super::OrderId;

pub struct Unit;

#[derive(Debug, Clone, Copy)]
pub struct VisionRange(pub SimScalar);

/// Stable unit identity, independent of weapons and research.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum UnitKind { Infantry, Cannon, Worker, Scout, Heavy, Ranged }

impl UnitKind {
    pub const ALL: [Self; 6] = [Self::Infantry, Self::Cannon, Self::Worker, Self::Scout, Self::Heavy, Self::Ranged];
    pub fn name(self) -> &'static str { match self {
        Self::Infantry => "Infantry", Self::Cannon => "Cannon", Self::Worker => "Worker",
        Self::Scout => "Scout", Self::Heavy => "Heavy", Self::Ranged => "Ranged",
    } }
    pub fn radius(self) -> SimScalar { match self {
        Self::Cannon => crate::s!(1.6) * crate::s!(2), Self::Scout => crate::s!(1.2),
        Self::Heavy => crate::s!(2.4), _ => crate::s!(1.6),
    } }
    pub fn speed(self) -> SimScalar { match self {
        Self::Cannon => crate::s!(10), Self::Scout => crate::s!(32),
        Self::Heavy => crate::s!(14), Self::Ranged => crate::s!(18), _ => crate::s!(20),
    } }
    /// Sight range in world units, measured from the unit centre.
    pub fn vision_range(self) -> SimScalar { match self {
        Self::Infantry => crate::s!(80), Self::Cannon => crate::s!(440),
        Self::Worker => crate::s!(64), Self::Scout => crate::s!(128),
        Self::Heavy => crate::s!(64), Self::Ranged => crate::s!(96),
    } }
    pub fn health(self) -> SimScalar { match self {
        Self::Scout => crate::s!(55), Self::Heavy => crate::s!(220),
        Self::Ranged => crate::s!(75), _ => crate::s!(100),
    } }
    pub fn mass(self) -> SimScalar { match self {
        Self::Cannon => crate::s!(4), Self::Heavy => crate::s!(3),
        Self::Scout => crate::s!(0.65), _ => crate::s!(1),
    } }
    pub fn weapons(self) -> super::Weapons {
        use super::{Attack, Ranged, Weapons};
        use crate::s;
        let melee = |damage, reload| Attack { damage, reload, min_range: s!(0), range: s!(1) };
        match self {
            Self::Infantry => crate::example::TEST_UNIT_WEAPONS,
            Self::Cannon => crate::example::CANNON_WEAPONS,
            Self::Worker => Weapons::default(),
            Self::Scout => Weapons::new(Some(melee(s!(4), 12)), None),
            Self::Heavy => Weapons::new(Some(melee(s!(15), 14)), None),
            Self::Ranged => Weapons::new(None, Some(Ranged {
                attack: Attack { damage: s!(12), reload: 24, min_range: s!(2), range: s!(64) },
                speed: s!(120), radius: s!(0.4), ttl: 16,
            })),
        }
    }
    pub(super) fn rank(self) -> u8 { match self {
        Self::Heavy => 0, Self::Infantry => 1, Self::Scout => 2,
        Self::Ranged => 3, Self::Cannon => 4, Self::Worker => 5,
    } }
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
        self.post
            .as_ref()
            .filter(|post| self.combat_target.is_none() && self.queue.len() == 1 && self.following == Some(post.order))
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
