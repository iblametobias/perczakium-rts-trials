//! Buildings occupy solid tiles, have health and execute paid tasks in order.

use std::{collections::VecDeque, hash::{Hash, Hasher}};

use crate::{
    map::{TILE_SIZE, Tile},
    s,
    sim_math::*,
};

use super::{Collider, Game, Health, Position, Team, TeamMember, Unit};

pub type BuildingId = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuildingTask { MakeUnit, MakeCannon, MakeWorker, UpgradeSpeed, UnlockCannon }

impl BuildingTask {
    pub fn name(self) -> &'static str { match self { Self::MakeUnit => "Unit", Self::MakeCannon => "Cannon", Self::MakeWorker => "Worker", Self::UpgradeSpeed => "Speed", Self::UnlockCannon => "Unlock" } }
    pub fn is_unit(self) -> bool { matches!(self, Self::MakeUnit | Self::MakeCannon | Self::MakeWorker) }
    fn duration(self, kind: BuildingKind) -> u32 {
        match self {
            Self::MakeUnit => match kind { BuildingKind::Producer { build_ticks, .. } => build_ticks, _ => 60 },
            Self::MakeCannon => 240, Self::MakeWorker => 60, Self::UpgradeSpeed => 300, Self::UnlockCannon => 400,
        }
    }
    pub fn cost(self, base: u32) -> u32 { match self { Self::MakeUnit => base, Self::MakeCannon => base.saturating_mul(30), Self::MakeWorker => 30, Self::UpgradeSpeed => 180, Self::UnlockCannon => 250 } }
}

/// Side of a building's footprint in tiles
const SIZE_TILES: i32 = 4;
/// Matches the collider of the unit that `spawn_unit` creates
const SPAWN_RADIUS: SimScalar = s!(1.6);
/// Distance between neighbouring spawn spots
const SPAWN_STEP: SimScalar = s!(4);
/// Rows of spawn spots around a building
const SPAWN_RINGS: i32 = 3;

/// Player-facing building types. Only these identifiers travel over the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildingType {
    Warehouse,
    Producer,
    Headquarters,
}

impl BuildingType {
    pub fn kind(self, unit_cap: u32) -> BuildingKind {
        match self {
            Self::Warehouse => BuildingKind::Warehouse,
            Self::Producer => BuildingKind::Producer { cost: 20, build_ticks: 60, unit_cap },
            Self::Headquarters => BuildingKind::Headquarters,
        }
    }

    pub fn cost(self) -> u32 {
        match self { Self::Warehouse => 80, Self::Producer => 120, Self::Headquarters => 0 }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Warehouse => "Warehouse",
            Self::Producer => "Producer",
            Self::Headquarters => "Headquarters",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum BuildingKind {
    Headquarters,
    Warehouse,
    /// Paid MakeUnit tasks take `build_ticks` and reserve population slots.
    Producer {
        cost: u32,
        build_ticks: u32,
        unit_cap: u32,
    },
}

#[derive(Debug, Clone)]
pub struct Building {
    pub id: BuildingId,
    pub health: Health,
    pub tasks: VecDeque<BuildingTask>,
    pub team: hecs::Entity,
    pub kind: BuildingKind,
    /// Corner with the smallest coordinates
    pub min: SimVec2,
    /// Ticks until the next payout or unit
    pub timer: u32,
    /// Construction work remaining. Zero means operational.
    pub construction: u32,
    pub speed_upgrade: bool,
    pub cannon_unlocked: bool,
    pub rally: Option<SimVec2>,
    rally_order: Option<super::OrderId>,
}

impl Building {
    pub fn size() -> SimScalar {
        TILE_SIZE * SimScalar::strict_from_num(SIZE_TILES)
    }

    pub fn footprint(&self) -> SimScalar { Self::size() * if matches!(self.kind, BuildingKind::Headquarters) { s!(2) } else { s!(1) } }

    pub fn building_type(&self) -> BuildingType {
        match self.kind {
            BuildingKind::Headquarters => BuildingType::Headquarters,
            BuildingKind::Warehouse => BuildingType::Warehouse,
            BuildingKind::Producer { .. } => BuildingType::Producer,
        }
    }

    pub fn max(&self) -> SimVec2 {
        self.min + SimVec2::splat(self.footprint())
    }

    pub(super) fn hash_state(&self, hash: &mut impl Hasher) {
        self.id.hash(hash);
        self.health.current.to_bits().hash(hash);
        self.health.max.to_bits().hash(hash);
        self.team.to_bits().get().hash(hash);
        match self.kind {
            BuildingKind::Headquarters => 2u8.hash(hash),
            BuildingKind::Warehouse => 0u8.hash(hash),
            BuildingKind::Producer {
                cost,
                build_ticks,
                unit_cap,
            } => (1u8, cost, build_ticks, unit_cap).hash(hash),
        }
        self.min.x.to_bits().hash(hash);
        self.min.y.to_bits().hash(hash);
        self.timer.hash(hash);
        self.construction.hash(hash); self.speed_upgrade.hash(hash); self.cannon_unlocked.hash(hash);
        self.rally_order.hash(hash);
        self.rally.is_some().hash(hash);
        if let Some(p) = self.rally { super::determinism::hash_vec2(p, hash); }
        self.tasks.len().hash(hash);
        for task in &self.tasks { (*task as u8).hash(hash); }
    }
}

impl Game {
    pub fn buildings(&self) -> &[Building] {
        &self.buildings
    }

    pub fn building(&self, id: BuildingId) -> Option<&Building> {
        self.buildings.binary_search_by_key(&id, |b| b.id).ok().map(|i| &self.buildings[i])
    }

    pub fn building_at(&self, team: hecs::Entity, point: SimVec2) -> Option<BuildingId> {
        self.buildings.iter().find(|b| b.team == team && point.x >= b.min.x && point.y >= b.min.y
            && point.x < b.max().x && point.y < b.max().y).map(|b| b.id)
    }

    /// Scenario initialization only.
    pub fn set_starting_resources(&mut self, team: hecs::Entity, amount: u32) {
        assert_eq!(self.current_tick(), 0);
        self.resources.insert(team, amount);
    }

    pub fn resources(&self, team: hecs::Entity) -> u32 {
        self.resources.get(&team).copied().unwrap_or(0)
    }

    /// Corner of the same tile-aligned footprint used by placement and preview.
    pub fn building_min(&self, center: SimVec2) -> SimVec2 {
        self.building_min_sized(center, SIZE_TILES)
    }

    fn building_min_sized(&self, center: SimVec2, side: i32) -> SimVec2 {
        let half = SimVec2::splat(TILE_SIZE * SimScalar::strict_from_num(side) / s!(2));
        self.map.tiles.tile_to_position(self.map.tiles.position_to_tile(center - half))
    }

    /// Reject walls, partial edge tiles and any intersecting unit collider.
    pub fn can_place_building(&self, center: SimVec2) -> bool {
        self.can_place_sized(center, SIZE_TILES)
    }

    fn can_place_sized(&self, center: SimVec2, side: i32) -> bool {
        if !center.in_world_range() { return false; }
        let min = self.building_min_sized(center, side);
        let max = min + SimVec2::splat(TILE_SIZE * SimScalar::strict_from_num(side));
        if min.x < s!(0) || min.y < s!(0) || max.x > self.map_border.x || max.y > self.map_border.y {
            return false;
        }
        if self.deposits.iter().any(|d| d.remaining != 0 && d.position == d.position.clamp(min,max)) { return false; }
        let first = self.map.tiles.position_to_tile(min);
        if !(0..side).all(|y| (0..side).all(|x| self.map.is_open(first + ivec2(x, y)))) {
            return false;
        }
        self.entities.query::<(&Position, &Collider)>().iter().all(|(pos, col)| {
            let nearest = pos.0.clamp(min, max);
            let d = pos.0 - nearest;
            d.x.abs() >= col.radius || d.y.abs() >= col.radius
                || d.length_squared() >= col.radius * col.radius
        })
    }

    pub fn buy_building(&mut self, team: hecs::Entity, center: SimVec2, kind: BuildingType) -> bool {
        if kind == BuildingType::Headquarters || self.eliminated.contains(&team) || self.resources(team) < kind.cost() { return false; }
        if !self.place_building(team, center, kind.kind(self.building_unit_cap)) { return false; }
        self.buildings.last_mut().unwrap().construction = if kind == BuildingType::Warehouse { 100 } else { 160 };
        *self.resources.entry(team).or_default() -= kind.cost();
        true
    }

    /// Places a free building for scenario initialization; player commands use buy_building.
    pub fn place_building(
        &mut self,
        team: hecs::Entity,
        center: SimVec2,
        kind: BuildingKind,
    ) -> bool {
        let side = if matches!(kind, BuildingKind::Headquarters) { SIZE_TILES * 2 } else { SIZE_TILES };
        if self.entities.get::<&Team>(team).is_err() || !self.can_place_sized(center, side) {
            return false;
        }
        let first = self.map.tiles.position_to_tile(self.building_min_sized(center, side));
        let tiles = || {
            (0..side)
                .flat_map(move |y| (0..side).map(move |x| first + ivec2(x, y)))
        };
        let id = self.next_building_id;
        self.next_building_id = id.checked_add(1).expect("building id exhausted");
        for tile in tiles() {
            let i = self.map.tiles.tile_to_index(tile).expect("open tile");
            self.map.tiles[i] = Tile::Wall;
            self.building_tiles.insert(i, id);
        }
        self.map_dirty = true;

        let timer = match kind {
            BuildingKind::Warehouse => 0,
            BuildingKind::Producer { .. } | BuildingKind::Headquarters => 0,
        };
        let hp = match kind {
            BuildingKind::Warehouse => s!(300),
            BuildingKind::Producer { .. } => s!(500),
            BuildingKind::Headquarters => s!(2000),
        };
        self.buildings.push(Building {
            id,
            health: Health::full(hp),
            tasks: VecDeque::new(),
            team,
            kind,
            min: self.map.tiles.tile_to_position(first),
            timer,
            construction: 0, speed_upgrade: false, cannon_unlocked: false,
            rally: None,
            rally_order: None,
        });
        if matches!(kind, BuildingKind::Headquarters) { self.participants.insert(team); }
        true
    }

    pub(super) fn is_built_on(&self, position: SimVec2) -> bool {
        self.map.tiles.position_to_index(position).is_some_and(|i| self.building_tiles.contains_key(&i))
    }

    pub(super) fn damage_building(&mut self, id: BuildingId, damage: SimScalar) {
        let Ok(i) = self.buildings.binary_search_by_key(&id, |b| b.id) else { return };
        let b = &mut self.buildings[i];
        b.health.current = (b.health.current - damage).max(s!(0));
        if b.health.current > s!(0) { return; }
        self.remove_building(i);
    }

    fn remove_building(&mut self, i: usize) {
        let b = self.buildings.remove(i);
        if matches!(b.kind, BuildingKind::Headquarters) {
            self.eliminated.insert(b.team);
            for (member, tasks) in self.entities.query_mut::<(&TeamMember, &mut super::Tasks)>() {
                if member.0 == b.team { *tasks = Default::default(); }
            }
        }
        let side = (b.footprint() / TILE_SIZE).to_num::<i32>();
        let first = self.map.tiles.position_to_tile(b.min);
        for y in 0..side {
            for x in 0..side {
                let i = self.map.tiles.tile_to_index(first + ivec2(x, y)).expect("building tile");
                self.building_tiles.remove(&i);
                self.map.tiles[i] = Tile::Open;
            }
        }
        self.map_dirty = true;
    }

    pub fn delete_buildings(&mut self, team: hecs::Entity, ids: &[BuildingId]) {
        for id in ids {
            if let Ok(i) = self.buildings.binary_search_by_key(id, |b| b.id)
                && self.buildings[i].team == team {
                self.remove_building(i);
            }
        }
    }

    pub fn set_rally(&mut self, team: hecs::Entity, ids: &[BuildingId], destination: SimVec2) {
        if !destination.in_world_range() || self.eliminated.contains(&team) { return; }
        let destination = destination.clamp(SimVec2::ZERO, self.map_border);
        for id in ids {
            if let Ok(i) = self.buildings.binary_search_by_key(id, |b| b.id)
                && self.buildings[i].team == team && matches!(self.buildings[i].kind, BuildingKind::Producer { .. }) {
                let b = &mut self.buildings[i];
                if b.rally != Some(destination) { b.rally_order = None; }
                b.rally = Some(destination);
            }
        }
    }

    pub fn can_queue_building_task(&self, team: hecs::Entity, id: BuildingId) -> bool {
        self.can_queue_task(team, id, BuildingTask::MakeUnit)
    }

    pub fn can_queue_task(&self, team: hecs::Entity, id: BuildingId, task: BuildingTask) -> bool {
        let Some(b) = self.building(id) else { return false };
        if b.team != team || b.construction != 0 || self.eliminated.contains(&team) { return false; }
        let (base, cap) = match b.kind {
            BuildingKind::Producer { cost, unit_cap, .. } => (cost, unit_cap),
            BuildingKind::Headquarters => (20, self.building_unit_cap),
            _ => return false,
        };
        let allowed = match task {
            BuildingTask::MakeWorker => matches!(b.kind, BuildingKind::Headquarters),
            BuildingTask::MakeUnit => matches!(b.kind, BuildingKind::Producer { .. }),
            BuildingTask::MakeCannon => b.cannon_unlocked,
            BuildingTask::UpgradeSpeed => matches!(b.kind, BuildingKind::Producer { .. }) && !b.speed_upgrade && !b.tasks.contains(&task),
            BuildingTask::UnlockCannon => matches!(b.kind, BuildingKind::Producer { .. }) && !b.cannon_unlocked && !b.tasks.contains(&task),
        };
        allowed && self.resources(team) >= task.cost(base)
            && (!task.is_unit() || self.committed_units(team) < cap as usize)
    }

    pub fn queue_building_tasks(&mut self, team: hecs::Entity, ids: &[BuildingId], task: BuildingTask, count: u8) -> u8 {
        let mut added = 0;
        for _ in 0..count.min(10) {
            let Some(i) = ids.iter().filter_map(|id| self.buildings.binary_search_by_key(id, |b| b.id).ok())
                .filter(|&i| self.can_queue_task(team, self.buildings[i].id, task))
                .min_by_key(|&i| { let b = &self.buildings[i]; (b.tasks.len(), b.timer, b.id) }) else { break };
            let b = &mut self.buildings[i];
            let base = match b.kind { BuildingKind::Producer { cost, .. } => cost, _ => 20 };
            *self.resources.entry(team).or_default() -= task.cost(base);
            if b.tasks.is_empty() { b.timer = task.duration(b.kind); }
            b.tasks.push_back(task);
            added += 1;
        }
        added
    }

    pub fn queue_building_task(&mut self, team: hecs::Entity, id: BuildingId, task: BuildingTask) -> bool {
        self.queue_building_tasks(team, &[id], task, 1) == 1
    }

    pub(super) fn update_buildings(&mut self) {
        for i in 0..self.buildings.len() {
            let b = &mut self.buildings[i];
            if b.construction != 0 || self.eliminated.contains(&b.team) { continue; }
            b.timer = b.timer.saturating_sub(1);
            let Some(&task) = b.tasks.front() else { continue };
            if b.timer != 0 { continue; }
            let (min, size, team, rally, rally_order, upgraded) = (b.min, b.footprint(), b.team, b.rally, b.rally_order, b.speed_upgrade);
            if task.is_unit() {
                let radius = if task == BuildingTask::MakeCannon { SPAWN_RADIUS * s!(2) } else { SPAWN_RADIUS };
                let Some(spot) = self.spawn_spot(min, size, radius) else { continue };
                let unit = match task {
                    BuildingTask::MakeUnit => self.spawn_unit(spot, TeamMember(team)),
                    BuildingTask::MakeCannon => self.spawn_cannon(spot, TeamMember(team)),
                    BuildingTask::MakeWorker => self.spawn_worker(spot, TeamMember(team)),
                    _ => unreachable!(),
                };
                if upgraded && task == BuildingTask::MakeUnit {
                    self.entities.get::<&mut super::Thrust>(unit).unwrap().0 *= s!(1.5);
                }
                if task != BuildingTask::MakeWorker && let Some(destination) = rally {
                    let order = if let Some(id) = rally_order.filter(|id| self.orders.contains_key(id)).or_else(|| self.buildings.iter().filter(|b| b.team == team && b.rally == Some(destination)).filter_map(|b| b.rally_order).find(|id| self.orders.contains_key(id))) {
                        self.entities.query_one_mut::<&mut super::Tasks>(unit).unwrap().queue.push_back(id);
                        self.form_up(id);
                        id
                    } else {
                        let id = self.next_order;
                        self.order([unit], destination, false);
                        id
                    };
                    self.buildings[i].rally_order = Some(order);
                }
            } else if task == BuildingTask::UpgradeSpeed {
                self.buildings[i].speed_upgrade = true;
            } else {
                self.buildings[i].cannon_unlocked = true;
            }
            let b = &mut self.buildings[i];
            b.tasks.pop_front();
            b.timer = b.tasks.front().map_or(0, |t| t.duration(b.kind));
        }
    }

    fn committed_units(&self, team: hecs::Entity) -> usize {
        let alive = self.entities.query::<(&Unit, &TeamMember)>().iter().filter(|(_, member)| member.0 == team).count();
        alive + self.buildings.iter().filter(|b| b.team == team).map(|b| b.tasks.iter().filter(|t| t.is_unit()).count()).sum::<usize>()
    }

    /// The first free spot around the footprint at `min`, closest ring first
    fn spawn_spot(&self, min: SimVec2, size: SimScalar, radius: SimScalar) -> Option<SimVec2> {
        let near: Vec<(SimVec2, SimScalar)> = {
            let reach = SPAWN_STEP * SimScalar::strict_from_num(SPAWN_RINGS + 1);
            let lo = min - SimVec2::splat(reach);
            let hi = min + SimVec2::splat(size + reach);
            self.entities
                .query::<(&Unit, &Position, &Collider)>()
                .iter()
                .map(|(_, pos, col)| (pos.0, col.radius))
                .filter(|(p, _)| p.x > lo.x && p.y > lo.y && p.x < hi.x && p.y < hi.y)
                .collect()
        };
        let r = SimVec2::splat(radius);
        let cells = (size / SPAWN_STEP).to_num::<i32>();

        (0..SPAWN_RINGS).find_map(|ring| {
            let n = cells + 2 * ring + 2;
            let corner = min
                - SimVec2::splat(SPAWN_STEP * SimScalar::strict_from_num(ring))
                - SimVec2::splat(SPAWN_STEP / s!(2));
            (0..n * n)
                .map(|i| (i % n, i / n))
                // only the border of the square, bottom row first
                .filter(|&(x, y)| x == 0 || y == 0 || x == n - 1 || y == n - 1)
                .rev()
                .map(|(x, y)| corner + SimVec2::from_ints(x, y) * SPAWN_STEP)
                .find(|&p| {
                    p == p.clamp(r, self.map_border - r)
                        && self.map.collide(p, radius) == p
                        && near.iter().all(|&(q, other)| p.distance_squared(q) >= (radius + other) * (radius + other))
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAREHOUSE: BuildingKind = BuildingKind::Warehouse;
    const PRODUCER: BuildingKind = BuildingKind::Producer {
        cost: 10,
        build_ticks: 3,
        unit_cap: 2,
    };

    fn units(game: &Game) -> usize {
        game.entities.query::<&Unit>().iter().count()
    }

    #[test]
    fn batch_balances_and_partially_fills_queues() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        let other = game.spawn_team();
        let producer = BuildingKind::Producer { cost: 10, build_ticks: 3, unit_cap: 9 };
        for (owner, x) in [(team, 64), (team, 128), (other, 192)] {
            assert!(game.place_building(owner, SimVec2::from_ints(x, 64), producer));
        }
        let [a, b, foreign] = std::array::from_fn(|i| game.buildings()[i].id);
        game.set_starting_resources(team, 75);
        assert_eq!(game.queue_building_tasks(team, &[foreign, b, a, b, u32::MAX], BuildingTask::MakeUnit, 10), 7);
        assert_eq!(game.building(a).unwrap().tasks.len(), 4);
        assert_eq!(game.building(b).unwrap().tasks.len(), 3);
        assert_eq!(game.building(foreign).unwrap().tasks.len(), 0);
        assert_eq!(game.resources(team), 5);
        game.set_starting_resources(team, 100);
        assert_eq!(game.queue_building_tasks(team, &[b, a], BuildingTask::MakeUnit, 10), 2);
        assert_eq!(game.building(a).unwrap().tasks.len(), 5);
        assert_eq!(game.building(b).unwrap().tasks.len(), 4);
        assert_eq!(game.resources(team), 80);
        assert_eq!(game.queue_building_tasks(team, &[a,b], BuildingTask::MakeUnit, 10), 0);
    }

    #[test]
    fn warehouse_has_no_passive_income() {
        let mut game = Game::new(SimVec2::from_ints(320,320));
        let team = game.spawn_team();
        assert!(game.place_building(team,SimVec2::from_ints(64,64),WAREHOUSE));
        for _ in 0..50 { game.update(); }
        assert_eq!(game.resources(team),0);
    }

    #[test]
    fn simultaneous_blueprints_charge_only_valid_placement() {
        let mut game = Game::new(SimVec2::from_ints(320,320));
        let a = game.spawn_team(); let b = game.spawn_team();
        game.set_starting_resources(a,250); game.set_starting_resources(b,250);
        let point = SimVec2::from_ints(64,64);
        for team in [a,b] {
            game.queue_next_command(super::super::Command::PlaceBuilding { team, center:point, kind:BuildingType::Warehouse }).unwrap();
        }
        game.update();
        assert_eq!(game.buildings().len(),1);
        assert_eq!(game.buildings()[0].construction,100);
        assert_eq!(game.resources(a),170); assert_eq!(game.resources(b),250);
    }

    #[test]
    fn placement_rejects_walls_edges_units_and_invalid_teams() {
        let mut game = Game::new(SimVec2::from_ints(324, 324));
        let team = game.spawn_team();
        let other = game.spawn_team();
        let center = SimVec2::from_ints(64, 64);
        assert!(game.can_place_building(center));
        assert_eq!(game.building_min(SimVec2::from_ints(67, 69)), SimVec2::from_ints(48, 48));
        assert!(!game.can_place_building(SimVec2::from_ints(4, 4)));
        assert!(!game.can_place_building(SimVec2::from_ints(312, 312)));
        game.set_tile(center, Tile::Wall);
        assert!(!game.can_place_building(center));
        game.set_tile(center, Tile::Open);
        let unit = game.spawn_unit(SimVec2::from_ints(81, 64), TeamMember(other));
        assert!(!game.can_place_building(center)); // collider overlaps the building edge
        assert!(!game.place_building(unit, SimVec2::from_ints(160, 160), WAREHOUSE));
        game.entities.despawn(unit).unwrap();
        assert!(game.place_building(team, center, WAREHOUSE));
        assert!(!game.can_place_building(center));
    }

    #[test]
    fn idle_production_destruction_and_stale_tasks() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        let center = SimVec2::from_ints(160, 160);
        assert!(!game.buy_building(team, center, BuildingType::Producer));
        game.set_starting_resources(team, 140);
        assert!(game.buy_building(team, center, BuildingType::Producer));
        let id = game.buildings()[0].id;
        for _ in 0..50 { game.update(); }
        assert_eq!(units(&game), 0);
        assert_eq!(game.resources(team), 20);
        assert!(!game.queue_building_task(team, id, BuildingTask::MakeUnit));
        game.damage_building(id, s!(500));
        assert!(game.building(id).is_none());
        assert!(game.can_place_building(center));
        assert!(game.map_dirty);
        assert!(game.place_building(team, center, PRODUCER));
        assert_ne!(game.buildings()[0].id, id);
        assert!(!game.queue_building_task(team, id, BuildingTask::MakeUnit));
        for _ in 0..50 { game.update(); }
        assert_eq!(units(&game), 0);
    }

    #[test]
    fn footprint_is_solid_and_cannot_be_erased() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        let center = SimVec2::from_ints(64, 64);
        assert!(game.place_building(team, center, WAREHOUSE));
        assert!(!game.place_building(team, center, WAREHOUSE));
        game.set_tile(center, Tile::Open);
        assert!(game.map.is_wall(game.map.tiles.position_to_tile(center)));
    }
}

#[cfg(test)]
mod gameplay3_tests {
    use super::*;

    #[test]
    fn headquarters_footprint_deletion_and_victory() {
        let mut game = Game::new(SimVec2::from_ints(320,320));
        let a = game.spawn_team();
        let b = game.spawn_team();
        for (team, x) in [(a,64),(b,256)] {
            assert!(game.place_building(team, SimVec2::from_ints(x,64), BuildingKind::Headquarters));
        }
        let id = game.buildings()[1].id;
        assert_eq!(game.building(id).unwrap().footprint(), Building::size() * s!(2));
        let min = game.building(id).unwrap().min;
        game.delete_buildings(a, &[id]);
        assert!(game.building(id).is_some());
        game.damage_building(id, s!(2000));
        assert!(game.building(id).is_none());
        assert_eq!(game.winner(), Some(a));
        assert!(game.match_finished());
        assert!(game.map.is_open(game.map.tiles.position_to_tile(min)));
    }

    #[test]
    fn upgrades_and_shared_rally() {
        let mut g = Game::new(SimVec2::from_ints(320,320));
        let team = g.spawn_team();
        g.set_starting_resources(team,2000);
        for x in [64,128] {
            assert!(g.place_building(team,SimVec2::from_ints(x,64),BuildingKind::Producer { cost:20,build_ticks:3,unit_cap:20 }));
        }
        let a = g.buildings()[0].id; let b = g.buildings()[1].id;
        assert!(!g.can_queue_task(team,a,BuildingTask::MakeCannon));
        assert!(g.queue_building_task(team,a,BuildingTask::UpgradeSpeed));
        assert!(g.queue_building_task(team,b,BuildingTask::UnlockCannon));
        for _ in 0..400 { g.update(); }
        assert!(g.building(a).unwrap().speed_upgrade);
        assert!(g.building(b).unwrap().cannon_unlocked);
        g.set_rally(team,&[a,b],SimVec2::from_ints(200,200));
        assert_eq!(g.queue_building_tasks(team,&[a,b],BuildingTask::MakeUnit,2),2);
        for _ in 0..6 { g.update(); }
        let units: Vec<_> = g.entities.query::<(hecs::Entity,&super::super::Tasks)>().iter().map(|(id,t)| (id,t.queue[0])).collect();
        assert_eq!(units.len(),2); assert_eq!(units[0].1,units[1].1);
        assert!(units.iter().any(|(id,_)| (g.unit_speed(*id).unwrap()-s!(30)).abs()<s!(0.01)));
        assert!(g.queue_building_task(team,b,BuildingTask::MakeCannon));
    }

}
