use crate::{s, sim_math::*};

// Record the actual method name and create its profiler on first use (or after a drain).
macro_rules! measure {
    ($game:ident, $method:ident($($arg:expr),* $(,)?)) => {{
        let start = std::time::Instant::now();
        let result = $game.$method($($arg),*);
        let elapsed = start.elapsed();
        $game.profilers.entry(stringify!($method))
            .or_insert_with($crate::profiler::Profiler::new).record_tick(elapsed);
        result
    }};
}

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
#[cfg(test)]
mod gameplay5_tests;
mod units;
mod team;
mod state;
pub(crate) mod terrain;

use std::collections::HashMap;

use crate::{
    example::test_unit_builder,
    map::{Map, Tile},
    profiler::Profiler,
};

use state::{Navigation, PhysicsState, CombatState, EconomyState, CommandBuffer};

pub use building::{Building, BuildingInfo, BuildingKind, BuildingTask, BuildingType, Construction, Footprint, Production, RallyPoint, Upgrades};
pub use combat::{Attack, Health, Projectile, Ranged, Weapons};
pub use command::{Command, CommandTickError};
pub use flow::{APPLY_DELAY, CrowdParams};
pub use orders::OrderId;
pub use physics::{Body, BodyQuery};
pub use team::{Team, TeamMember, Resources, Participant, Eliminated};
pub use units::{
    Collider, KineticBody, Mass, Position, PreviousPosition, Resistance, Rotation, Tasks,
    Thrust, Unit, UnitKind, Velocity, VisionRange,
};

pub struct Game {
    pub entities: hecs::World,
    map_border: SimVec2,
    pub map: Map,
    /// Change only before the first tick
    pub crowd: CrowdParams,
    /// Producer population cap, configured before the first tick.
    pub building_unit_cap: u32,
    navigation: Navigation,
    physics: PhysicsState,
    combat_state: CombatState,
    economy_state: EconomyState,
    command_buffer: CommandBuffer,
    tick: usize,
    profilers: HashMap<&'static str, Profiler>,
}

impl Game {
    pub fn new(map_border: SimVec2) -> Self {
        assert!(
            map_border.in_world_range() && map_border.x >= s!(8) && map_border.y >= s!(8),
            "invalid world dimensions"
        );
        Self {
            map_border,
            map: Map::new(map_border),
            crowd: CrowdParams::default(),
            building_unit_cap: 800,
            navigation: Navigation::default(),
            physics: PhysicsState::new(map_border),
            combat_state: CombatState::new(map_border),
            economy_state: EconomyState::default(),
            command_buffer: CommandBuffer::default(),
            tick: 0,
            entities: hecs::World::new(),
            profilers: HashMap::new(),
        }
    }

    pub fn update(&mut self) {
        let dt = TICK_DT;

        self.tick += 1;
        if self.match_finished() {
            self.command_buffer.queued.remove(&self.tick);
            self.store_previous_positions();
            for shot in &mut self.combat_state.projectiles { shot.previous = shot.position; }
            return;
        }
        self.apply_commands();
        measure!(self, update_workers());
        self.refresh_attack_targets();
        self.store_previous_positions();
        let active = self.sweep_orders();

        if std::mem::take(&mut self.navigation.map_dirty) {
            self.rebuild_flow_fields();
        } else {
            self.repath(&active);
        }
        measure!(self, update_flow_fields());
        measure!(self, update_economic_fields());
        self.advance_tasks();
        if self.tick % orders::RESORT_TICKS == 0 {
            self.resort_posts();
        }

        measure!(self, rebuild_spacial_grid());
        measure!(self, steer_and_integrate(dt));
        self.clamp_to_map();

        for _ in 0..2 {
            measure!(self, rebuild_spacial_grid());
            measure!(self, resolve_collisions());
        }
        self.clamp_to_map();

        measure!(self, combat());
        measure!(self, update_buildings());
        self.eliminate_stranded_teams();
    }

    pub fn spawn_cannon(&mut self, pos: SimVec2, team: TeamMember) -> hecs::Entity {
        self.spawn_typed_unit(pos, team, UnitKind::Cannon)
    }

    pub fn unit_kind(&self, id: hecs::Entity) -> UnitKind {
        self.entities.get::<&UnitKind>(id).map_or(UnitKind::Infantry, |k| *k)
    }

    pub fn spawn_typed_unit(&mut self, pos: SimVec2, team: TeamMember, kind: UnitKind) -> hecs::Entity {
        let id = self.spawn_unit(pos, team);
        let drag = crate::example::TEST_UNIT_RESISTANCE * kind.mass();
        *self.entities.get::<&mut UnitKind>(id).unwrap() = kind;
        self.entities.get::<&mut VisionRange>(id).unwrap().0 = kind.vision_range();
        self.entities.get::<&mut Collider>(id).unwrap().radius = kind.radius();
        self.entities.get::<&mut Mass>(id).unwrap().0 = kind.mass();
        self.entities.get::<&mut Resistance>(id).unwrap().0 = drag;
        self.entities.get::<&mut Thrust>(id).unwrap().0 = drag * kind.speed();
        *self.entities.get::<&mut Health>(id).unwrap() = Health::full(kind.health());
        *self.entities.get::<&mut Weapons>(id).unwrap() = kind.weapons();
        if kind == UnitKind::Worker { self.entities.insert_one(id, Worker::default()).unwrap(); }
        id
    }

    pub fn unit_speed(&self, id: hecs::Entity) -> Option<SimScalar> {
        Some(div(self.entities.get::<&Thrust>(id).ok()?.0, self.entities.get::<&Resistance>(id).ok()?.0))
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
            self.navigation.map_dirty |= self.map.set(position, tile);
        }
    }

    pub fn take_profilers(&mut self) -> HashMap<&'static str, Profiler> {
        std::mem::take(&mut self.profilers)
    }
}
