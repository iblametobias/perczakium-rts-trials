use std::{cell::OnceCell, collections::{BTreeSet, HashMap}, sync::{Arc, mpsc}, time::Duration};

use macroquad::{color, math::Vec2, shapes, texture::{self, DrawTextureParams, Image, Texture2D}};


use crate::{camera::Camera, map::{FlowField, Map, TILE_SIZE, Tile}, spatial_index::{SpacialIndex, SpacialyIndexable}, update_manager::Profiler};



const GRID_CELL_SIZE: f32 = 8.0;

const COLLISION_ITERATIONS: usize = 4;
const MAX_SOLVER_DRIFT: f32 = 2.0;
const _: () =
    assert!(GRID_CELL_SIZE >= 2.0 * TEST_UNIT_COLLIDER.radius + 2.0 * MAX_SOLVER_DRIFT);

const CIRCLE_TEXTURE_SIZE: u16 = 32;

const TASK_PRIORITY: f32 = 1.0;

const BLOCK_REACH: f32 = 2.0;
const BLOCK_CONE: f32 = 0.5;
const BLOCK_SPEED_FRACTION: f32 = 0.8;
const BLOCKED_BACKOFF: f32 = 0.2;

const ARRIVAL_RADIUS: f32 = 128.0;

/// Every flow field is refreshed once in this many ticks
const REPATH_TICKS: usize = 12;
/// A batch of flow fields is applied this many ticks after it is submitted
pub const APPLY_DELAY: usize = 3;
/// A team settling around its goal does not count as a crowd for itself
const GOAL_CALM_RADIUS: f32 = 160.0;
const STUCK_SPEED: f32 = 5.0;
const STUCK_LOAD: u32 = 3;

const AVOID_PRIORITY: f32 = 3.0;
const AVOID_PREDICTION_TIME: f32 = 0.5;
const AVOID_MARGIN: f32 = 0.8;
const AVOID_VIEW_RANGE: f32 = 8.0;


/// Owns everything it reads, so it can run while the game moves on
struct FlowJob {
    team:        hecs::Entity,
    generation:  u32,
    map:         Arc<Map>,
    destination: Vec2,
    load:        Vec<u32>,
}

struct FlowBatch {
    apply_tick: usize,
    fields:     mpsc::Receiver<Vec<(hecs::Entity, u32, FlowField)>>,
}

pub struct Game {
    pub entities:   hecs::World,
    map_border:     Vec2,
    pub map:        Map,
    flows:          HashMap<hecs::Entity, FlowField>,
    map_dirty:      bool,
    tick:           usize,
    repath_cursor:  usize,
    /// Teams waiting for a new flow field
    pending:        BTreeSet<hecs::Entity>,
    /// Bumped on every order, to drop fields built for an older one
    generations:    HashMap<hecs::Entity, u32>,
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
            flows:          HashMap::new(),
            map_dirty:      false,
            tick:           0,
            repath_cursor:  0,
            pending:        BTreeSet::new(),
            generations:    HashMap::new(),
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
        self.store_previous_positions();

        if std::mem::take(&mut self.map_dirty) {
            self.rebuild_flow_fields();
        } else {
            self.repath();
        }
        self.update_flow_fields();

        self.measure("rebuild_spacial_grid", Self::rebuild_spacial_grid);
        self.measure("steer_and_integrate", |g| g.steer_and_integrate(dt));
        self.clamp_to_map();

        for _ in 0..2 {
            self.measure("rebuild_spacial_grid", Self::rebuild_spacial_grid);
            self.measure("resolve_collisions", Self::resolve_collisions);
        }
        self.clamp_to_map();
    }

    pub fn render(&self, alpha: f32, camera: &Camera) {
        for (i, &tile) in (&self.map.tiles).into_iter().enumerate() {
            if tile == Tile::Wall {
                let p = camera.to_screen_position(self.map.tiles.index_to_position(i));
                let s = TILE_SIZE * camera.zoom;
                shapes::draw_rectangle(p.x, p.y, s, s, color::GRAY);
            }
        }

        let circle = self.circle.get_or_init(circle_texture);

        for (pos, prev, col, team) in self.entities
            .query::<(&Position, &PreviousPosition, &Collider, Option<&TeamMember>)>()
            .iter()
        {
            let color = team
                .and_then(|t| self.entities.get::<&TeamColor>(t.0).ok())
                .map_or(color::WHITE, |c| c.0);

            let p = camera.to_screen_position(prev.0.lerp(pos.0, alpha));

            let r = col.radius * camera.zoom;

            texture::draw_texture_ex(circle, p.x - r, p.y - r, color, DrawTextureParams {
                dest_size: Some(Vec2::splat(2.0 * r)),
                ..Default::default()
            });
        }
    }

    pub fn spawn_team(&mut self, color: color::Color) -> hecs::Entity {
        self.entities.spawn((TeamColor(color),))
    }

    pub fn spawn_unit(&mut self, pos: Vec2, team: TeamMember) -> hecs::Entity {
        self.entities.spawn(test_unit_builder(pos, team).build())
    }

    pub fn set_task(&mut self, destination: Vec2, team: hecs::Entity) {
        self.entities
            .insert_one(team, TeamTask { destination, _attack: false })
            .unwrap();
        *self.generations.entry(team).or_default() += 1;
        self.pending.insert(team);
    }

    pub fn set_tile(&mut self, position: Vec2, tile: Tile) {
        self.map_dirty |= self.map.set(position, tile);
    }

    /// Call after editing `map` directly
    pub fn rebuild_flow_fields(&mut self) {
        for (team, _) in self.tasks() {
            self.pending.insert(team);
        }
    }

    /// Batches applied so far, and how many of them the main thread had to wait for
    pub fn flow_batch_stats(&self) -> (usize, usize) {
        (self.batches, self.waits)
    }

    fn tasks(&mut self) -> Vec<(hecs::Entity, Vec2)> {
        self.entities.query_mut::<(hecs::Entity, &TeamTask)>()
            .into_iter()
            .map(|(team, task)| (team, task.destination))
            .collect()
    }

    /// Refreshes one team's field at a time, to spread the cost over ticks
    fn repath(&mut self) {
        let tasks = self.tasks();

        if tasks.is_empty() || self.tick % (REPATH_TICKS / tasks.len()).max(1) != 0 { return; }

        let (team, _) = tasks[self.repath_cursor % tasks.len()];
        self.repath_cursor += 1;
        self.pending.insert(team);
    }

    /// Applies the batch that is due, then submits the pending teams if none is in flight
    fn update_flow_fields(&mut self) {
        let due = self.batch.as_ref().is_some_and(|b| b.apply_tick == self.tick);
        let submit = !self.pending.is_empty() && (due || self.batch.is_none());

        if !due && !submit { return; }

        self.measure("flow_fields", |g| {
            if due { g.apply_batch(); }
            if submit { g.submit_batch(); }
        });
    }

    fn apply_batch(&mut self) {
        let Some(batch) = self.batch.take() else { return };

        let fields = batch.fields.try_recv().unwrap_or_else(|_| {
            self.waits += 1;
            batch.fields.recv().expect("flow field job died")
        });
        self.batches += 1;

        for (team, generation, flow) in fields {
            if self.generation(team) == generation {
                self.flows.insert(team, flow);
            }
        }
    }

    fn submit_batch(&mut self) {
        use rayon::prelude::*;

        let map = Arc::new(self.map.clone());
        let mut jobs = Vec::new();

        for team in std::mem::take(&mut self.pending) {
            let Ok(destination) = self.entities.get::<&TeamTask>(team).map(|t| t.destination) else {
                continue;
            };

            jobs.push(FlowJob {
                team,
                generation: self.generation(team),
                map:        map.clone(),
                destination,
                load:       self.crowd_load(team, destination),
            });
        }

        if jobs.is_empty() { return; }

        let (sender, fields) = mpsc::channel();
        rayon::spawn(move || {
            let built = jobs.into_par_iter()
                .map(|job| (job.team, job.generation, FlowField::new(&job.map, job.destination, &job.load)))
                .collect();

            // fails only if the game is already gone
            let _ = sender.send(built);
        });

        self.batch = Some(FlowBatch { apply_tick: self.tick + APPLY_DELAY, fields });
    }

    fn generation(&self, team: hecs::Entity) -> u32 {
        self.generations.get(&team).copied().unwrap_or(0)
    }

    /// Weight of the units on each tile, as seen by `team` heading to `destination`
    fn crowd_load(&mut self, team: hecs::Entity, destination: Vec2) -> Vec<u32> {
        let mut load = vec![0; self.map.tiles.get_tile_count()];

        for (pos, vel, member) in self.entities.query_mut::<(&Position, &Velocity, &TeamMember)>() {
            if member.0 == team && pos.0.distance_squared(destination) < GOAL_CALM_RADIUS * GOAL_CALM_RADIUS {
                continue;
            }

            if let Some(i) = self.map.tiles.position_to_index(pos.0) {
                load[i] += if vel.0.length_squared() < STUCK_SPEED * STUCK_SPEED { STUCK_LOAD } else { 1 };
            }
        }

        load
    }

    pub fn unset_task(&mut self, team: hecs::Entity) {
        let _ = self.entities.remove_one::<TeamTask>(team);
        *self.generations.entry(team).or_default() += 1;
        self.pending.remove(&team);
        self.flows.remove(&team);
    }

    fn store_previous_positions(&mut self) {
        for (pos, prev) in self.entities.query_mut::<(&Position, &mut PreviousPosition)>() {
            prev.0 = pos.0;
        }
    }

    fn steer_and_integrate(&mut self, dt: f32) {
        let grid = &self.spacial_grid;
        let flows = &self.flows;

        use rayon::prelude::*;

        self.entities.query_mut::<(
            hecs::Entity,
            &mut Position,
            &mut Velocity,
            &Mass,
            &Thrust,
            &Resistance,
            &Collider,
            &TeamMember,
        )>().into_iter_batched(256)
            .par_bridge()
            .for_each(|batch|
                for (this, pos, vel, mass, thrust, drag, col, team) in batch {
                let task = flows
                    .get(&team.0)
                    .map_or(Vec2::ZERO, |flow| flow.steer(pos.0, ARRIVAL_RADIUS));

                let (avoid, blockers) = avoidance(
                    grid, this, pos.0, vel.0, col.radius, mass.0,
                    task.normalize_or_zero(),
                    thrust.0 / drag.0,
                );

                let task = task / (1.0 + BLOCKED_BACKOFF * blockers as f32);

                let steer = (task * TASK_PRIORITY + avoid * AVOID_PRIORITY).clamp_length_max(1.0);
                let force = steer * thrust.0 - vel.0 * drag.0;

                vel.0 += force / mass.0 * dt;
                pos.0 += vel.0 * dt;
            },
        );
    }

    fn solve_pair(a: &mut Body, b: &mut Body) {
        let delta = a.position - b.position;
        let min = a.radius + b.radius;
        let d2 = delta.length_squared();
        if d2 >= min * min { return; }

        let d = d2.sqrt();
        let n = if d > 1e-6 { delta / d } else { Vec2::X };
        let wa = b.mass / (a.mass + b.mass);
        let pen = min - d;

        a.position += n * pen * wa;
        b.position -= n * pen * (1.0 - wa);

        let closing = (a.velocity - b.velocity).dot(n);
        if closing < 0.0 {
            a.velocity -= n * closing * wa;
            b.velocity += n * closing * (1.0 - wa);
        }
    }

    fn resolve_collisions(&mut self) {
        self.pairs.clear();
        let values = self.spacial_grid.values();
        let pairs = &mut self.pairs;
        self.spacial_grid.for_each_pair(|i, j| {
            let (a, b) = (&values[i], &values[j]);
            let reach = a.radius + b.radius + 2.0 * MAX_SOLVER_DRIFT;
            if a.position.distance_squared(b.position) < reach * reach {
                pairs.push((i as u32, j as u32));
            }
        });

        for _ in 0..COLLISION_ITERATIONS {
            let values = self.spacial_grid.values_mut();
            for (i, j) in self.pairs.iter().map(|&(i, j)| (i as usize, j as usize)) {
                let (l, r) = values.split_at_mut(j);
                Self::solve_pair(&mut l[i], &mut r[0]);
            }

            for (b, home) in self.spacial_grid.values_with_home_mut() {
                let p = home + (b.position - home).clamp_length_max(MAX_SOLVER_DRIFT);
                let r = Vec2::splat(b.radius);
                b.position = self.map.collide(p, b.radius).clamp(r, self.map_border - r);
            }
        }

        for b in self.spacial_grid.values() {
            if let Ok((pos, vel)) =
                self.entities.query_one_mut::<(&mut Position, &mut Velocity)>(b.entity)
            {
                pos.0 = b.position;
                vel.0 = b.velocity;
            }
        }
    }

    fn clamp_to_map(&mut self) {
        let border = self.map_border;
        let map = &self.map;
        for (pos, vel, col) in self.entities.query_mut::<(&mut Position, &mut Velocity, &Collider)>() {
            let r = Vec2::splat(col.radius);
            let free = map.collide(pos.0, col.radius);

            // drop the velocity pointing into the wall, so units slide along it
            let normal = (free - pos.0).normalize_or_zero();
            vel.0 -= normal * vel.0.dot(normal).min(0.0);

            pos.0 = free.clamp(r, border - r);
        }
    }

    fn rebuild_spacial_grid(&mut self) {
        self.spacial_grid.rebuild(
            &mut self.entities.query_mut::<BodyQuery>().into_iter().map(Body::from)
        );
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

/// White antialiased disc, tinted when drawn
fn circle_texture() -> Texture2D {
    let size = CIRCLE_TEXTURE_SIZE;
    let half = size as f32 / 2.0;
    let mut image = Image::gen_image_color(size, size, color::BLANK);

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - half;
            let dy = y as f32 + 0.5 - half;
            let alpha = (half - dx.hypot(dy)).clamp(0.0, 1.0);

            image.set_pixel(x as u32, y as u32, color::Color::new(1.0, 1.0, 1.0, alpha));
        }
    }

    Texture2D::from_image(&image)
}

fn avoidance(
    grid:      &SpacialIndex<Body>,
    this:      hecs::Entity,
    pos:       Vec2,
    vel:       Vec2,
    radius:    f32,
    mass:      f32,
    task_dir:  Vec2,
    max_speed: f32,
) -> (Vec2, u32) {
    let mut sum = Vec2::ZERO;
    let mut blockers = 0u32;

    grid.for_each_near(pos, AVOID_VIEW_RANGE, |other| {
        if other.entity == this { return; }

        let rel_pos = other.position - pos;
        let dist_sq = rel_pos.length_squared();
        if dist_sq > AVOID_VIEW_RANGE * AVOID_VIEW_RANGE { return; }

        let reach = BLOCK_REACH * (radius + other.radius);
        if dist_sq < reach * reach
            && rel_pos.dot(task_dir) > BLOCK_CONE * dist_sq.sqrt()
            && other.velocity.dot(task_dir) < BLOCK_SPEED_FRACTION * max_speed
        {
            blockers += 1;
        }

        let rel_vel = other.velocity - vel;
        let rel_speed_sq = rel_vel.length_squared();


        let t = if rel_speed_sq > 1e-3 {
            (-rel_pos.dot(rel_vel) / rel_speed_sq).clamp(0.0, AVOID_PREDICTION_TIME)
        } else {
            0.0
        };

        let safe_distance = radius + other.radius + AVOID_MARGIN;
        let future_offset = rel_pos + rel_vel * t;
        let future_dist = future_offset.length();

        if future_dist < safe_distance {
            let strength = (1.0 - future_dist / safe_distance) * other.mass / mass;
            sum -= future_offset.normalize_or_zero() * strength;
        }
    });

    (sum.clamp_length_max(1.0), blockers)
}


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

#[derive(Default, Debug, Clone, Copy)]
pub struct TeamTask {
    destination: Vec2,
    _attack:     bool,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Collider {
    radius: f32,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Thrust(f32);

#[derive(Default, Debug, Clone, Copy)]
pub struct Resistance(f32);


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
const TEST_UNIT_COLLIDER: Collider = Collider { radius: 1.6 };

fn test_unit_builder(pos: Vec2, team: TeamMember) -> hecs::EntityBuilder {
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
        .add_bundle(get_unit_movement_spec(
            TEST_UNIT_ACCELERATION_TIME,
            TEST_UNIT_SPEED,
            TEST_UNIT_MASS,
        ))
        .add(team);

    builder
}


#[derive(hecs::Query)]
pub struct BodyQuery<'a> {
    pub position: &'a Position,
    pub velocity: &'a Velocity,
    pub collider: &'a Collider,
    pub mass:     &'a Mass,
    pub entity:   hecs::Entity,
}

#[derive(Clone, Copy)]
pub struct Body {
    pub position: Vec2,
    pub velocity: Vec2,
    pub radius:   f32,
    pub mass:     f32,
    pub entity:   hecs::Entity,
}

impl SpacialyIndexable for Body {
    fn position(&self) -> Vec2 {
        self.position
    }

    const DUMMY: Self = Self {
        position: Vec2::ZERO,
        velocity: Vec2::ZERO,
        radius:   0.0,
        mass:     0.0,
        entity:   hecs::Entity::DANGLING,
    };
}

impl<'a> From<BodyQuery<'a>> for Body {
    fn from(q: BodyQuery<'a>) -> Self {
        Self {
            position: q.position.0,
            velocity: q.velocity.0,
            radius:   q.collider.radius,
            mass:     q.mass.0,
            entity:   q.entity,
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use macroquad::math::vec2;

    const DT: Duration = Duration::from_millis(50);

    fn one_unit(map_size: Vec2, start: Vec2) -> (Game, hecs::Entity, hecs::Entity) {
        let mut game = Game::new(map_size);
        let team = game.spawn_team(color::RED);
        let unit = game.spawn_unit(start, TeamMember(team));
        (game, team, unit)
    }

    fn step(game: &mut Game, unit: hecs::Entity) -> Vec2 {
        game.update(DT);
        game.entities.get::<&Position>(unit).unwrap().0
    }

    #[test]
    fn field_is_held_until_its_tick() {
        let start = vec2(160.0, 160.0);
        let (mut game, team, unit) = one_unit(vec2(320.0, 320.0), start);
        game.set_task(vec2(300.0, 160.0), team);

        game.update(DT);
        // give the job time to finish early
        std::thread::sleep(Duration::from_millis(100));
        for _ in 1..APPLY_DELAY {
            assert_eq!(step(&mut game, unit), start);
        }
        assert!(step(&mut game, unit).x > start.x);
        assert_eq!(game.flow_batch_stats(), (1, 0));
    }

    #[test]
    fn late_field_is_waited_for() {
        let start = vec2(160.0, 160.0);
        let (mut game, team, unit) = one_unit(vec2(320.0, 320.0), start);
        game.set_task(vec2(300.0, 160.0), team);
        game.update(DT);

        // hand the real result over long after its tick is reached
        let real = game.batch.take().unwrap();
        let (sender, fields) = mpsc::channel();
        std::thread::spawn(move || {
            let built = real.fields.recv().unwrap();
            std::thread::sleep(Duration::from_millis(300));
            sender.send(built).unwrap();
        });
        game.batch = Some(FlowBatch { apply_tick: real.apply_tick, fields });

        for _ in 1..APPLY_DELAY {
            assert_eq!(step(&mut game, unit), start);
        }
        assert!(step(&mut game, unit).x > start.x);
        assert_eq!(game.flow_batch_stats(), (1, 1));
    }

    #[test]
    fn cancelled_order_never_applies() {
        let start = vec2(160.0, 160.0);
        let (mut game, team, unit) = one_unit(vec2(320.0, 320.0), start);
        game.set_task(vec2(300.0, 160.0), team);
        game.update(DT);
        game.unset_task(team);

        for _ in 0..APPLY_DELAY * 4 {
            assert_eq!(step(&mut game, unit), start);
        }
    }

    #[test]
    fn replaced_order_never_applies() {
        let start = vec2(160.0, 160.0);
        for cancel_first in [false, true] {
            let (mut game, team, unit) = one_unit(vec2(320.0, 320.0), start);
            game.set_task(vec2(300.0, 160.0), team);
            game.update(DT);
            if cancel_first { game.unset_task(team); }
            game.set_task(vec2(20.0, 160.0), team);

            // the second batch leaves when the stale one is due
            for _ in 1..2 * APPLY_DELAY {
                assert_eq!(step(&mut game, unit), start);
            }
            assert!(step(&mut game, unit).x < start.x);
        }
    }

    /// Orders, cancellations and wall edits while batches are in flight
    fn scripted_run() -> Vec<[u32; 4]> {
        let mut game = Game::new(vec2(640.0, 360.0));
        game.map.fill_rect(vec2(312.0, 80.0), vec2(328.0, 280.0), Tile::Wall);

        let corners = [vec2(80.0, 80.0), vec2(560.0, 280.0), vec2(80.0, 280.0), vec2(560.0, 80.0)];
        let teams = corners.map(|corner| {
            let team = game.spawn_team(color::RED);
            for i in 0..100 {
                let offset = vec2((i % 10) as f32, (i / 10) as f32) * 4.0;
                game.spawn_unit(corner + offset, TeamMember(team));
            }
            team
        });
        for i in 0..4 {
            game.set_task(corners[i ^ 1], teams[i]);
        }

        for tick in 0..300 {
            if tick % 7 == 0 {
                let x = 100.0 + (tick / 7 % 40) as f32 * 8.0;
                game.set_tile(vec2(x, 180.0), Tile::Wall);
            }
            if tick == 41 { game.set_task(corners[2], teams[0]); }
            if tick == 42 { game.unset_task(teams[1]); }
            if tick == 90 { game.set_task(corners[0], teams[1]); }
            game.update(DT);
        }

        game.entities.query_mut::<(&Position, &Velocity)>()
            .into_iter()
            .map(|(p, v)| [p.0.x, p.0.y, v.0.x, v.0.y].map(f32::to_bits))
            .collect()
    }

    #[test]
    fn identical_runs_are_bit_identical() {
        assert_eq!(scripted_run(), scripted_run());
    }
}
