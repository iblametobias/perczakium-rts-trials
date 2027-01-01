//! Persistent subsystem state. Entity components remain in the shared World.
use super::{
    Body, Command, OrderId, Projectile, ResourceDeposit,
    combat::{TARGET_CELL_SIZE, Target},
    economy_flow::EconomicNavigation,
    flow::FlowBatch,
    orders::Order,
    physics::GRID_CELL_SIZE,
};
use crate::{map::FlowField, sim_math::SimVec2, spatial_index::SpacialIndex};
use std::collections::{BTreeMap, HashMap, VecDeque};

#[derive(Default)]
pub(super) struct Navigation {
    pub(super) orders: BTreeMap<OrderId, Order>,
    pub(super) next_order: OrderId,
    pub(super) flows: HashMap<OrderId, FlowField>,
    pub(super) economic: EconomicNavigation,
    pub(super) map_dirty: bool,
    pub(super) repath_cursor: usize,
    pub(super) pending: VecDeque<OrderId>,
    pub(super) batch: Option<FlowBatch>,
    pub(super) batches: usize,
    pub(super) waits: usize,
    /// Tile occupancy index; the building footprint component is authoritative.
    pub(super) building_tiles: BTreeMap<usize, hecs::Entity>,
}

pub(super) struct PhysicsState {
    pub(super) spacial_grid: SpacialIndex<Body>,
    pub(super) pairs: Vec<(u32, u32)>,
}
impl PhysicsState {
    pub(super) fn new(border: SimVec2) -> Self {
        Self {
            spacial_grid: SpacialIndex::new(border, GRID_CELL_SIZE),
            pairs: Vec::new(),
        }
    }
}

pub(super) struct CombatState {
    pub(super) target_grid: SpacialIndex<Target>,
    pub(super) projectiles: Vec<Projectile>,
}
impl CombatState {
    pub(super) fn new(border: SimVec2) -> Self {
        Self {
            target_grid: SpacialIndex::new(border, TARGET_CELL_SIZE),
            projectiles: Vec::new(),
        }
    }
}

#[derive(Default)]
pub(super) struct EconomyState {
    pub(super) deposits: Vec<ResourceDeposit>,
    pub(super) initial_ore: u32,
}

#[derive(Default)]
pub(super) struct CommandBuffer {
    pub(super) queued: BTreeMap<usize, Vec<Command>>,
}
