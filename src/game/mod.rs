mod command;
mod determinism;
mod flow;
mod orders;
mod physics;
mod render;
mod units;
#[cfg(test)]
mod tests;

use std::{cell::OnceCell, collections::{BTreeMap, HashMap, VecDeque}, time::Duration};

use macroquad::{color, math::Vec2, texture::Texture2D};

use crate::{map::{FlowField, Map, Tile}, spatial_index::SpacialIndex, update_manager::Profiler};

use flow::FlowBatch;
use orders::Order;
use physics::GRID_CELL_SIZE;
use units::test_unit_builder;

pub use command::{Command, CommandTickError};
pub use flow::APPLY_DELAY;
pub use orders::OrderId;
pub use physics::{Body, BodyQuery};
pub use units::{Collider, KineticBody, Mass, Position, PreviousPosition, Resistance, Tasks, TeamColor, TeamMember, Thrust, Unit, Velocity};

pub struct Game {
    pub entities:   hecs::World,
    map_border:     Vec2,
    pub map:        Map,
    orders:         BTreeMap<OrderId, Order>,
    next_order:     OrderId,
    flows:          HashMap<OrderId, FlowField>,
    map_dirty:      bool,
    tick:           usize,
    commands:       BTreeMap<usize, Vec<Command>>,
    repath_cursor:  usize,
    /// Orders waiting for a new flow field
    pending:        VecDeque<OrderId>,
    batch:          Option<FlowBatch>,
    batches:        usize,
    waits:          usize,
    spacial_grid:   SpacialIndex<Body>,
    pairs:          Vec<(u32, u32)>,
    profilers:      HashMap<&'static str, Profiler>,
    /// Made on first render, since headless runs have no graphics context
    circle:         OnceCell<Texture2D>,
}

impl Game {
    pub fn new(map_border: Vec2) -> Self {
        let mut p = HashMap::new();

        p.insert("rebuild_spacial_grid", Profiler::new());
        p.insert("steer_and_integrate", Profiler::new());
        p.insert("resolve_collisions", Profiler::new());
        p.insert("flow_fields", Profiler::new());

        Self {
            map_border,
            map:            Map::new(map_border),
            orders:         BTreeMap::new(),
            next_order:     0,
            flows:          HashMap::new(),
            map_dirty:      false,
            tick:           0,
            commands:       BTreeMap::new(),
            repath_cursor:  0,
            pending:        VecDeque::new(),
            batch:          None,
            batches:        0,
            waits:          0,
            entities:       hecs::World::new(),
            pairs:          Vec::new(),
            spacial_grid:   SpacialIndex::new(map_border, GRID_CELL_SIZE),
            profilers:      p,
            circle:         OnceCell::new(),
        }
    }

    pub fn update(&mut self, delta_time: Duration) {
        let dt = delta_time.as_secs_f32();

        self.tick += 1;
        self.apply_commands();
        self.store_previous_positions();
        let active = self.sweep_orders();

        if std::mem::take(&mut self.map_dirty) {
            self.rebuild_flow_fields();
        } else {
            self.repath(&active);
        }
        self.update_flow_fields();
        self.advance_tasks();

        self.measure("rebuild_spacial_grid", Self::rebuild_spacial_grid);
        self.measure("steer_and_integrate", |g| g.steer_and_integrate(dt));
        self.clamp_to_map();

        for _ in 0..2 {
            self.measure("rebuild_spacial_grid", Self::rebuild_spacial_grid);
            self.measure("resolve_collisions", Self::resolve_collisions);
        }
        self.clamp_to_map();
    }

    pub fn spawn_team(&mut self, color: color::Color) -> hecs::Entity {
        self.entities.spawn((TeamColor(color),))
    }

    pub fn spawn_unit(&mut self, pos: Vec2, team: TeamMember) -> hecs::Entity {
        self.entities.spawn(test_unit_builder(pos, team).build())
    }

    pub fn set_tile(&mut self, position: Vec2, tile: Tile) {
        self.map_dirty |= self.map.set(position, tile);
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
