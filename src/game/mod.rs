use crate::{s, sim_math::*};
mod building;
mod economy;
mod economy_flow;
pub use economy_flow::EconomicFlowStats;
pub use economy::{ResourceDeposit, Worker};
mod combat;
mod command;
mod determinism;
mod flow;
mod formation;
mod orders;
mod physics;
mod render;
pub use render::Renderer;
#[cfg(test)]
mod tests;
mod units;
pub(crate) mod terrain;

use std::collections::{BTreeMap, HashMap, VecDeque};

use crate::{
    example::test_unit_builder,
    map::{FlowField, Map, Tile},
    profiler::Profiler,
    spatial_index::SpacialIndex,
};

use flow::FlowBatch;
use orders::Order;
use physics::GRID_CELL_SIZE;

pub use building::{Building, BuildingId, BuildingKind, BuildingTask, BuildingType};
pub use combat::{AttackTarget, Attack, Health, Projectile, Ranged, Weapons};
pub use command::{Command, CommandTickError};
pub use flow::{APPLY_DELAY, CrowdParams};
pub use orders::OrderId;
pub use physics::{Body, BodyQuery};
pub use units::{
    Collider, KineticBody, Mass, Position, PreviousPosition, Resistance, Rotation, Tasks, Team, TeamMember,
    Thrust, Unit, Velocity,
};

pub struct Game {
    pub entities: hecs::World,
    map_border: SimVec2,
    pub map: Map,
    /// Change only before the first tick
    pub crowd: CrowdParams,
    /// Producer population cap, configured before the first tick.
    pub building_unit_cap: u32,
    orders: BTreeMap<OrderId, Order>,
    next_order: OrderId,
    flows: HashMap<OrderId, FlowField>,
    economic: economy_flow::EconomicNavigation,
    map_dirty: bool,
    tick: usize,
    commands: BTreeMap<usize, Vec<Command>>,
    repath_cursor: usize,
    /// Orders waiting for a new flow field
    pending: VecDeque<OrderId>,
    batch: Option<FlowBatch>,
    batches: usize,
    waits: usize,
    spacial_grid: SpacialIndex<Body>,
    pairs: Vec<(u32, u32)>,
    target_grid: SpacialIndex<combat::Target>,
    projectiles: Vec<Projectile>,
    buildings: Vec<Building>,
    next_building_id: BuildingId,
    building_tiles: BTreeMap<usize, BuildingId>,
    deposits: Vec<ResourceDeposit>,
    resources: BTreeMap<hecs::Entity, u32>,
    participants: std::collections::BTreeSet<hecs::Entity>,
    eliminated: std::collections::BTreeSet<hecs::Entity>,
    profilers: HashMap<&'static str, Profiler>,
}

impl Game {
    pub fn new(map_border: SimVec2) -> Self {
        assert!(
            map_border.in_world_range() && map_border.x >= s!(8) && map_border.y >= s!(8),
            "invalid world dimensions"
        );
        let mut p = HashMap::new();

        p.insert("rebuild_spacial_grid", Profiler::new());
        p.insert("steer_and_integrate", Profiler::new());
        p.insert("resolve_collisions", Profiler::new());
        p.insert("combat", Profiler::new());
        p.insert("flow_fields", Profiler::new());
        p.insert("economic_fields", Profiler::new());

        Self {
            map_border,
            map: Map::new(map_border),
            crowd: CrowdParams::default(),
            building_unit_cap: 800,
            orders: BTreeMap::new(),
            next_order: 0,
            flows: HashMap::new(),
            economic: Default::default(),
            map_dirty: false,
            tick: 0,
            commands: BTreeMap::new(),
            repath_cursor: 0,
            pending: VecDeque::new(),
            batch: None,
            batches: 0,
            waits: 0,
            entities: hecs::World::new(),
            pairs: Vec::new(),
            spacial_grid: SpacialIndex::new(map_border, GRID_CELL_SIZE),
            target_grid: SpacialIndex::new(map_border, combat::TARGET_CELL_SIZE),
            projectiles: Vec::new(),
            buildings: Vec::new(),
            next_building_id: 0,
            building_tiles: BTreeMap::new(),
            deposits: Vec::new(),
            resources: BTreeMap::new(),
            participants: Default::default(),
            eliminated: Default::default(),
            profilers: p,
        }
    }

    pub fn update(&mut self) {
        let dt = TICK_DT;

        self.tick += 1;
        if self.match_finished() {
            self.commands.remove(&self.tick);
            self.store_previous_positions();
            for shot in &mut self.projectiles { shot.previous = shot.position; }
            return;
        }
        self.apply_commands();
        self.update_workers();
        self.refresh_attack_targets();
        self.store_previous_positions();
        let active = self.sweep_orders();

        if std::mem::take(&mut self.map_dirty) {
            self.rebuild_flow_fields();
        } else {
            self.repath(&active);
        }
        self.update_flow_fields();
        self.measure("economic_fields", Self::update_economic_fields);
        self.advance_tasks();
        if self.tick % orders::RESORT_TICKS == 0 {
            self.resort_posts();
        }

        self.measure("rebuild_spacial_grid", Self::rebuild_spacial_grid);
        self.measure("steer_and_integrate", |g| g.steer_and_integrate(dt));
        self.clamp_to_map();

        for _ in 0..2 {
            self.measure("rebuild_spacial_grid", Self::rebuild_spacial_grid);
            self.measure("resolve_collisions", Self::resolve_collisions);
        }
        self.clamp_to_map();

        self.measure("combat", Self::combat);
        self.update_buildings();
    }

    pub fn is_active(&self, team: hecs::Entity) -> bool { self.participants.contains(&team) && !self.eliminated.contains(&team) }

    pub fn match_finished(&self) -> bool { self.participants.len() > 1 && self.participants.difference(&self.eliminated).count() <= 1 }
    pub fn winner(&self) -> Option<hecs::Entity> {
        if !self.match_finished() { return None; }
        self.participants.difference(&self.eliminated).next().copied()
    }

    pub fn spawn_cannon(&mut self, pos: SimVec2, team: TeamMember) -> hecs::Entity {
        let id = self.spawn_unit(pos, team);
        *self.entities.get::<&mut Weapons>(id).unwrap() = crate::example::CANNON_WEAPONS;
        self.entities.get::<&mut Collider>(id).unwrap().radius *= s!(2);
        self.entities.get::<&mut Mass>(id).unwrap().0 *= s!(4);
        self.entities.get::<&mut Thrust>(id).unwrap().0 *= s!(2);
        self.entities.get::<&mut Resistance>(id).unwrap().0 *= s!(4);
        id
    }

    pub fn unit_speed(&self, id: hecs::Entity) -> Option<SimScalar> {
        Some(div(self.entities.get::<&Thrust>(id).ok()?.0, self.entities.get::<&Resistance>(id).ok()?.0))
    }

    pub fn spawn_team(&mut self) -> hecs::Entity {
        self.entities.spawn((Team,))
    }

    pub fn spawn_unit(&mut self, pos: SimVec2, team: TeamMember) -> hecs::Entity {
        assert!(
            pos.in_world_range()
                && pos.x >= s!(0)
                && pos.y >= s!(0)
                && pos.x <= self.map_border.x
                && pos.y <= self.map_border.y,
            "spawn outside map"
        );
        self.entities.spawn(test_unit_builder(pos, team).build())
    }

    pub fn set_tile(&mut self, position: SimVec2, tile: Tile) {
        if !self.is_built_on(position) {
            self.map_dirty |= self.map.set(position, tile);
        }
    }

    fn measure(&mut self, name: &str, f: impl FnOnce(&mut Self)) {
        let t = std::time::Instant::now();
        f(self);
        let elapsed = t.elapsed();
        self.profilers.get_mut(name).unwrap().record_tick(elapsed);
    }

    pub fn take_profilers(&mut self) -> HashMap<&str, Profiler> {
        std::mem::take(&mut self.profilers)
    }
}
