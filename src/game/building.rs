//! Buildings occupy solid tiles, have health and execute paid tasks in order.

use hecs::Entity;
use std::{
    collections::VecDeque,
    hash::{Hash, Hasher},
};

use crate::{
    map::{TILE_SIZE, Tile},
    s,
    sim_math::*,
};

use super::{
    Collider, Game, Health, Participant, Position, Resources, Team, TeamMember, Unit, UnitKind,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BuildingTask(pub u8);

#[allow(non_upper_case_globals)]
impl BuildingTask {
    pub const MakeUnit: Self = Self(0);
    pub const MakeCannon: Self = Self(1);
    pub const MakeWorker: Self = Self(2);
    pub const UpgradeSpeed: Self = Self(3);
    pub const UnlockCannon: Self = Self(4);
    pub const MakeScout: Self = Self(5);
    pub const MakeHeavy: Self = Self(6);
    pub const MakeRanged: Self = Self(7);
    pub const ALL: [Self; 8] = [
        Self::MakeUnit,
        Self::MakeCannon,
        Self::MakeWorker,
        Self::UpgradeSpeed,
        Self::UnlockCannon,
        Self::MakeScout,
        Self::MakeHeavy,
        Self::MakeRanged,
    ];
    pub fn from_code(code: u8) -> Option<Self> {
        super::stats().ability(Self(code)).map(|_| Self(code))
    }
    pub fn stats(self) -> &'static super::AbilityStats {
        super::stats().ability(self).expect("ability id")
    }
    pub fn unit_kind(self) -> Option<UnitKind> {
        match &self.stats().action {
            super::AbilityAction::Spawn(id) => Some(*id),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match &self.stats().action {
            super::AbilityAction::Spawn(id) | super::AbilityAction::Upgrade(id) => id.name(),
            super::AbilityAction::Technology(t) if t == "speed" => "Speed",
            super::AbilityAction::Technology(t) if t == "unlock_cannon" => "Unlock",
            super::AbilityAction::Technology(t) => t,
        }
    }
    pub fn is_unit(self) -> bool {
        self.unit_kind().is_some()
    }
    fn duration(self, kind: BuildingKind) -> u32 {
        // Explicit scenario overrides remain available for stress fixtures.
        if self == Self::MakeUnit
            && let BuildingKind::Producer { build_ticks, .. } = kind
        {
            return build_ticks;
        }
        self.stats().time
    }
    pub fn cost(self, base: u32) -> u32 {
        if self == Self::MakeUnit {
            return base;
        }
        if self == Self::MakeCannon {
            let default = Self::MakeUnit.stats().cost.max(1);
            return ((u64::from(self.stats().cost) * u64::from(base)) / u64::from(default))
                .min(u64::from(u32::MAX)) as u32;
        }
        self.stats().cost
    }
}

/// Side of a building's footprint in tiles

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
    Tower,
}

impl BuildingType {
    pub fn code(self) -> u8 {
        match self {
            Self::Warehouse => 0,
            Self::Producer => 1,
            Self::Headquarters => 2,
            Self::Tower => 3,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => Self::Warehouse,
            1 => Self::Producer,
            2 => Self::Headquarters,
            3 => Self::Tower,
            _ => return None,
        })
    }

    pub fn kind(self, unit_cap: u32) -> BuildingKind {
        match self {
            Self::Warehouse => BuildingKind::Warehouse,
            Self::Producer => BuildingKind::Producer {
                cost: BuildingTask::MakeUnit.stats().cost,
                build_ticks: BuildingTask::MakeUnit.stats().time,
                unit_cap,
            },
            Self::Headquarters => BuildingKind::Headquarters,
            Self::Tower => BuildingKind::Tower,
        }
    }

    pub fn cost(self) -> u32 {
        self.stats().building.as_ref().unwrap().cost
    }

    pub fn footprint(self) -> SimScalar {
        TILE_SIZE * SimScalar::strict_from_num(self.stats().building.as_ref().unwrap().footprint)
    }

    pub fn name(self) -> &'static str {
        &self.stats().display_name
    }
}

#[derive(Debug, Clone, Copy)]
pub enum BuildingKind {
    Headquarters,
    Warehouse,
    Tower,
    /// Paid MakeUnit tasks take `build_ticks` and reserve population slots.
    Producer {
        cost: u32,
        build_ticks: u32,
        unit_cap: u32,
    },
}

/// Building identity and fixed configuration. Other data lives in components.
#[derive(Debug, Clone, Copy)]
pub struct Building {
    pub kind: BuildingKind,
}

#[derive(Debug, Clone, Copy)]
pub struct Footprint {
    pub min: SimVec2,
    pub size: SimScalar,
}
impl Footprint {
    pub fn max(self) -> SimVec2 {
        self.min + SimVec2::splat(self.size)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Construction(pub u32);

#[derive(Debug, Default)]
pub struct Production {
    pub tasks: VecDeque<BuildingTask>,
    pub timer: u32,
}

#[derive(Debug, Default)]
pub struct RallyPoint {
    pub destination: Option<SimVec2>,
    pub order: Option<super::OrderId>,
}

#[derive(Debug, Default)]
pub struct Upgrades {
    pub speed: bool,
    pub cannon: bool,
    pub technologies: std::collections::BTreeSet<String>,
}
impl Upgrades {
    pub fn has(&self, name: &str) -> bool {
        self.technologies.contains(name)
            || match name {
                "speed" => self.speed,
                "unlock_cannon" => self.cannon,
                _ => false,
            }
    }
    fn complete(&mut self, name: &str) {
        self.technologies.insert(name.to_owned());
        if name == "speed" {
            self.speed = true;
        }
        if name == "unlock_cannon" {
            self.cannon = true;
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct TowerCooldown(pub(super) u32);

impl Building {
    pub fn tower_attack() -> super::Attack {
        BuildingType::Tower
            .stats()
            .direct_attack
            .expect("tower attack")
    }

    pub fn size() -> SimScalar {
        BuildingType::Warehouse.footprint()
    }
    pub fn building_type(&self) -> BuildingType {
        match self.kind {
            BuildingKind::Headquarters => BuildingType::Headquarters,
            BuildingKind::Warehouse => BuildingType::Warehouse,
            BuildingKind::Tower => BuildingType::Tower,
            BuildingKind::Producer { .. } => BuildingType::Producer,
        }
    }
}

/// Small, cheap read model for simulation geometry and construction queries.
#[derive(Clone, Copy)]
pub(super) struct BuildingSite {
    pub(super) id: Entity,
    pub(super) team: Entity,
    pub(super) kind: BuildingKind,
    pub(super) min: SimVec2,
    pub(super) size: SimScalar,
    pub(super) construction: u32,
}
impl BuildingSite {
    pub(super) fn max(&self) -> SimVec2 {
        self.min + SimVec2::splat(self.size)
    }
}

pub(super) fn building_site(world: &hecs::World, id: Entity) -> Option<BuildingSite> {
    let kind = world.get::<&Building>(id).ok()?.kind;
    let team = world.get::<&TeamMember>(id).ok()?.0;
    let footprint = *world.get::<&Footprint>(id).ok()?;
    let construction = world.get::<&Construction>(id).ok()?.0;
    Some(BuildingSite {
        id,
        kind,
        team,
        min: footprint.min,
        size: footprint.size,
        construction,
    })
}

/// Owned snapshot for UI and state inspection. Never stored in the simulation.
#[derive(Debug, Clone)]
pub struct BuildingInfo {
    pub id: Entity,
    pub health: Health,
    pub tasks: VecDeque<BuildingTask>,
    pub team: Entity,
    pub kind: BuildingKind,
    pub min: SimVec2,
    size: SimScalar,
    pub timer: u32,
    pub construction: u32,
    pub speed_upgrade: bool,
    pub cannon_unlocked: bool,
    pub rally: Option<SimVec2>,
}
impl BuildingInfo {
    pub fn task_cost(&self, task: BuildingTask) -> u32 {
        task.cost(match self.kind {
            BuildingKind::Producer { cost, .. } => cost,
            _ => BuildingTask::MakeUnit.stats().cost,
        })
    }
    pub fn unit_cap(&self, default: u32) -> u32 {
        match self.kind {
            BuildingKind::Producer { unit_cap, .. } => unit_cap,
            _ => default,
        }
    }
    pub fn footprint(&self) -> SimScalar {
        self.size
    }
    pub fn building_type(&self) -> BuildingType {
        Building { kind: self.kind }.building_type()
    }
    pub fn max(&self) -> SimVec2 {
        self.min + SimVec2::splat(self.size)
    }
}

impl Game {
    pub(super) fn building_sites(&self) -> Vec<BuildingSite> {
        let mut sites: Vec<_> = self
            .entities
            .query::<(Entity, &Building, &TeamMember, &Footprint, &Construction)>()
            .iter()
            .map(|(id, b, t, f, c)| BuildingSite {
                id,
                kind: b.kind,
                team: t.0,
                min: f.min,
                size: f.size,
                construction: c.0,
            })
            .collect();
        sites.sort_unstable_by_key(|b| b.id);
        sites
    }

    pub(super) fn hash_buildings(&self, hash: &mut impl Hasher) {
        let sites = self.building_sites();
        sites.len().hash(hash);
        for b in sites {
            b.id.to_bits().get().hash(hash);
            b.team.to_bits().get().hash(hash);
            match b.kind {
                BuildingKind::Headquarters => 2u8.hash(hash),
                BuildingKind::Warehouse => 0u8.hash(hash),
                BuildingKind::Tower => 3u8.hash(hash),
                BuildingKind::Producer {
                    cost,
                    build_ticks,
                    unit_cap,
                } => (1u8, cost, build_ticks, unit_cap).hash(hash),
            }
            super::determinism::hash_vec2(b.min, hash);
            b.size.to_bits().hash(hash);
            b.construction.hash(hash);
            let health = self.entities.get::<&Health>(b.id).expect("building health");
            health.current.to_bits().hash(hash);
            health.max.to_bits().hash(hash);
            health.armor.to_bits().hash(hash);
            let production = self.entities.get::<&Production>(b.id).ok();
            production.is_some().hash(hash);
            if let Some(p) = production {
                p.timer.hash(hash);
                p.tasks.len().hash(hash);
                for task in &p.tasks {
                    task.hash(hash);
                }
            }
            if let Ok(cd) = self.entities.get::<&TowerCooldown>(b.id) {
                cd.0.hash(hash);
            }
            let rally = self.entities.get::<&RallyPoint>(b.id).ok();
            rally.is_some().hash(hash);
            if let Some(r) = rally {
                r.order.hash(hash);
                r.destination.is_some().hash(hash);
                if let Some(p) = r.destination {
                    super::determinism::hash_vec2(p, hash);
                }
            }
        }
    }

    /// Building snapshots in stable entity order.
    pub fn buildings(&self) -> impl ExactSizeIterator<Item = BuildingInfo> + '_ {
        self.building_sites()
            .into_iter()
            .map(|b| self.building(b.id).expect("building components"))
    }

    pub fn building(&self, id: Entity) -> Option<BuildingInfo> {
        let b = building_site(&self.entities, id)?;
        let health = *self.entities.get::<&Health>(id).ok()?;
        let production = self.entities.get::<&Production>(id).ok();
        let upgrades = self.entities.get::<&Upgrades>(b.team).ok();
        let rally = self.entities.get::<&RallyPoint>(id).ok();
        Some(BuildingInfo {
            id,
            health,
            team: b.team,
            kind: b.kind,
            min: b.min,
            size: b.size,
            construction: b.construction,
            tasks: production
                .as_ref()
                .map_or_else(VecDeque::new, |p| p.tasks.clone()),
            timer: production.as_ref().map_or(0, |p| p.timer),
            speed_upgrade: upgrades.as_ref().is_some_and(|u| u.speed),
            cannon_unlocked: upgrades.as_ref().is_some_and(|u| u.cannon),
            rally: rally.as_ref().and_then(|r| r.destination),
        })
    }

    pub fn building_at(&self, team: Entity, point: SimVec2) -> Option<Entity> {
        self.building_sites()
            .into_iter()
            .find(|b| {
                b.team == team
                    && point.x >= b.min.x
                    && point.y >= b.min.y
                    && point.x < b.max().x
                    && point.y < b.max().y
            })
            .map(|b| b.id)
    }

    /// Corner of the same tile-aligned footprint used by placement and preview.
    pub fn building_min(&self, center: SimVec2) -> SimVec2 {
        self.building_min_kind(center, BuildingType::Warehouse)
    }

    pub fn building_min_kind(&self, center: SimVec2, kind: BuildingType) -> SimVec2 {
        self.building_min_sized(center, kind.stats().building.as_ref().unwrap().footprint)
    }

    fn building_min_sized(&self, center: SimVec2, side: i32) -> SimVec2 {
        let half = SimVec2::splat(TILE_SIZE * SimScalar::strict_from_num(side) / s!(2));
        self.map
            .tiles
            .tile_to_position(self.map.tiles.position_to_tile(center - half))
    }

    /// Reject walls, partial edge tiles and any intersecting unit collider.
    pub fn can_place_building(&self, center: SimVec2) -> bool {
        self.can_place_building_kind(center, BuildingType::Warehouse)
    }

    pub fn can_place_building_kind(&self, center: SimVec2, kind: BuildingType) -> bool {
        self.can_place_sized(center, kind.stats().building.as_ref().unwrap().footprint)
    }

    fn can_place_sized(&self, center: SimVec2, side: i32) -> bool {
        if !center.in_world_range() {
            return false;
        }
        let min = self.building_min_sized(center, side);
        let max = min + SimVec2::splat(TILE_SIZE * SimScalar::strict_from_num(side));
        if min.x < s!(0) || min.y < s!(0) || max.x > self.map_border.x || max.y > self.map_border.y
        {
            return false;
        }
        if self.economy_state.deposits.iter().any(|d| {
            d.remaining != 0
                && (d.position == d.position.clamp(min, max)
                    || d.access.is_some_and(|p| p == p.clamp(min, max)))
        }) {
            return false;
        }
        let first = self.map.tiles.position_to_tile(min);
        if !(0..side).all(|y| {
            (0..side).all(|x| self.map.tiles.get(first + ivec2(x, y)) == Some(&Tile::Open))
        }) {
            return false;
        }
        self.entities
            .query::<(&Position, &Collider)>()
            .iter()
            .all(|(pos, col)| {
                let nearest = pos.0.clamp(min, max);
                let d = pos.0 - nearest;
                d.x.abs() >= col.radius
                    || d.y.abs() >= col.radius
                    || d.length_squared() >= col.radius * col.radius
            })
    }

    pub fn building_available(&self, team: Entity, kind: BuildingType) -> bool {
        if self.entities.get::<&Team>(team).is_err()
            || self.is_eliminated(team)
            || self.resources(team) < kind.cost()
        {
            return false;
        }
        kind != BuildingType::Headquarters
            || !self
                .entities
                .query::<(&TeamMember, &Building)>()
                .iter()
                .any(|(t, b)| t.0 == team && matches!(b.kind, BuildingKind::Headquarters))
    }

    pub fn buy_building(
        &mut self,
        team: hecs::Entity,
        center: SimVec2,
        kind: BuildingType,
    ) -> bool {
        if !self.building_available(team, kind) {
            return false;
        }
        let construction = kind.stats().building.as_ref().unwrap().time;
        if !self.place_building_with_construction(
            team,
            center,
            kind.kind(self.building_unit_cap),
            construction,
        ) {
            return false;
        }
        self.entities.get::<&mut Resources>(team).unwrap().0 -= kind.cost();
        true
    }

    /// Places a free building for scenario initialization; player commands use buy_building.
    pub fn place_building(
        &mut self,
        team: hecs::Entity,
        center: SimVec2,
        kind: BuildingKind,
    ) -> bool {
        self.place_building_with_construction(team, center, kind, 0)
    }

    fn place_building_with_construction(
        &mut self,
        team: hecs::Entity,
        center: SimVec2,
        kind: BuildingKind,
        construction: u32,
    ) -> bool {
        let stats = Building { kind }.building_type().stats();
        let side = stats.building.as_ref().unwrap().footprint;
        if self.entities.get::<&Team>(team).is_err() || !self.can_place_sized(center, side) {
            return false;
        }
        let first = self
            .map
            .tiles
            .position_to_tile(self.building_min_sized(center, side));
        let tiles = || (0..side).flat_map(move |y| (0..side).map(move |x| first + ivec2(x, y)));
        let mut builder = stats.building_builder(
            kind,
            team,
            self.map.tiles.tile_to_position(first),
            construction,
        );
        let entity = self.entities.spawn(builder.build());
        for tile in tiles() {
            let i = self.map.tiles.tile_to_index(tile).expect("open tile");
            self.map.tiles[i] = Tile::Wall;
            self.navigation.building_tiles.insert(i, entity);
        }
        self.navigation.map_dirty = true;
        if matches!(kind, BuildingKind::Headquarters) {
            self.entities.insert_one(team, Participant).unwrap();
        }
        true
    }

    pub(super) fn is_built_on(&self, position: SimVec2) -> bool {
        self.map
            .tiles
            .position_to_index(position)
            .is_some_and(|i| self.navigation.building_tiles.contains_key(&i))
    }

    pub(super) fn damage_building(&mut self, id: Entity, damage: SimScalar) {
        if !self.entities.satisfies::<&Building>(id) {
            return;
        }
        let health = self
            .entities
            .query_one_mut::<&mut Health>(id)
            .expect("building health");
        health.apply_damage(damage);
        if health.current > s!(0) {
            return;
        }
        self.remove_building(id);
    }

    fn remove_building(&mut self, entity: Entity) {
        let Some(b) = building_site(&self.entities, entity) else {
            return;
        };
        let (kind, team, min, size) = (b.kind, b.team, b.min, b.size);
        self.entities.despawn(entity).expect("building entity");
        if matches!(kind, BuildingKind::Headquarters) {
            self.eliminate_team(team);
        }
        let side = (size / TILE_SIZE).to_num::<i32>();
        let first = self.map.tiles.position_to_tile(min);
        for y in 0..side {
            for x in 0..side {
                let i = self
                    .map
                    .tiles
                    .tile_to_index(first + ivec2(x, y))
                    .expect("building tile");
                self.navigation.building_tiles.remove(&i);
                self.map.tiles[i] = Tile::Open;
            }
        }
        self.navigation.map_dirty = true;
    }

    pub fn delete_buildings(&mut self, team: hecs::Entity, ids: &[Entity]) {
        for &id in ids {
            if building_site(&self.entities, id).is_some_and(|b| b.team == team) {
                self.remove_building(id);
            }
        }
    }

    pub fn set_rally(&mut self, team: hecs::Entity, ids: &[Entity], destination: SimVec2) {
        if !destination.in_world_range() || self.is_eliminated(team) {
            return;
        }
        let destination = destination.clamp(SimVec2::ZERO, self.map_border);
        for &id in ids {
            if !self.entities.satisfies::<&Building>(id)
                || !self
                    .entities
                    .get::<&TeamMember>(id)
                    .is_ok_and(|t| t.0 == team)
            {
                continue;
            }
            if let Ok(rally) = self.entities.query_one_mut::<&mut RallyPoint>(id) {
                if rally.destination != Some(destination) {
                    rally.order = None;
                }
                rally.destination = Some(destination);
            }
        }
    }

    pub fn can_queue_building_task(&self, team: hecs::Entity, id: Entity) -> bool {
        self.can_queue_task(team, id, BuildingTask::MakeUnit)
    }

    fn ability_source(&self, id: Entity) -> Option<UnitKind> {
        if let Some(b) = building_site(&self.entities, id) {
            if b.construction != 0 {
                return None;
            }
            return Some(Building { kind: b.kind }.building_type().stats().id);
        }
        self.entities.get::<&UnitKind>(id).ok().map(|k| *k)
    }

    fn task_context(&self, id: Entity) -> BuildingKind {
        self.entities
            .get::<&Building>(id)
            .map_or(BuildingKind::Warehouse, |b| b.kind)
    }

    fn ability_unlocked(&self, team: Entity, id: Entity, ability: &super::AbilityStats) -> bool {
        if !self
            .entities
            .get::<&TeamMember>(id)
            .is_ok_and(|t| t.0 == team)
            || self.is_eliminated(team)
            || !self.entities.satisfies::<&Production>(id)
        {
            return false;
        }
        let Ok(upgrades) = self.entities.get::<&Upgrades>(team) else {
            return false;
        };
        if self.entities.get::<&Production>(id).is_ok_and(|p| {
            p.tasks
                .iter()
                .any(|t| matches!(&t.stats().action, super::AbilityAction::Upgrade(_)))
        }) {
            return false;
        }
        if !ability.requires.iter().all(|r| upgrades.has(r)) {
            return false;
        }
        match &ability.action {
            super::AbilityAction::Technology(t) => !upgrades.has(t) &&
                !self.entities.query::<(&TeamMember, &Production)>().iter().any(|(m,p)| m.0 == team &&
                    p.tasks.iter().any(|task| matches!(&task.stats().action, super::AbilityAction::Technology(other) if other == t))),
            super::AbilityAction::Upgrade(_) => self.entities.get::<&Production>(id).is_ok_and(|p| p.tasks.is_empty()),
            super::AbilityAction::Spawn(_) => true,
        }
    }

    /// One eligible action per slot, highest priority first, ties by stable ID.
    pub fn available_abilities(&self, team: Entity, id: Entity) -> Vec<BuildingTask> {
        let Some(source) = self.ability_source(id) else {
            return Vec::new();
        };
        source
            .stats()
            .visible_abilities(|a| self.ability_unlocked(team, id, a))
    }

    pub fn building_task_available(&self, team: Entity, id: Entity, task: BuildingTask) -> bool {
        self.available_abilities(team, id).contains(&task)
    }

    pub fn task_ore_cost(&self, task: BuildingTask) -> u32 {
        if matches!(&task.stats().action, super::AbilityAction::Technology(t) if t=="unlock_cannon")
            && self.economy_state.initial_ore > 0
        {
            return (self.economy_state.initial_ore / 20).max(1);
        }
        task.stats().ore_cost
    }

    pub fn can_queue_task(&self, team: Entity, id: Entity, task: BuildingTask) -> bool {
        if !self.building_task_available(team, id, task) {
            return false;
        }
        let (base, cap) = match self.task_context(id) {
            BuildingKind::Producer { cost, unit_cap, .. } => (cost, unit_cap),
            _ => (BuildingTask::MakeUnit.stats().cost, self.building_unit_cap),
        };
        self.resources(team) >= task.cost(base)
            && self.ore(team) >= self.task_ore_cost(task)
            && (!task.is_unit() || self.committed_units(team) < cap as usize)
    }

    pub fn queue_building_tasks(
        &mut self,
        team: hecs::Entity,
        ids: &[Entity],
        task: BuildingTask,
        count: u8,
    ) -> u8 {
        let mut added = 0;
        for _ in 0..count.min(10) {
            let Some(id) = ids
                .iter()
                .copied()
                .filter(|&id| self.can_queue_task(team, id, task))
                .min_by_key(|&id| {
                    let p = self.entities.get::<&Production>(id).unwrap();
                    (p.tasks.len(), p.timer, id)
                })
            else {
                break;
            };
            let kind = self.task_context(id);
            let base = match kind {
                BuildingKind::Producer { cost, .. } => cost,
                _ => BuildingTask::MakeUnit.stats().cost,
            };
            let ore = self.task_ore_cost(task);
            {
                let mut r = self.entities.get::<&mut Resources>(team).unwrap();
                r.0 -= task.cost(base);
                r.1 -= ore;
            }
            let p = self
                .entities
                .query_one_mut::<&mut Production>(id)
                .expect("production");
            if p.tasks.is_empty() {
                p.timer = task.duration(kind);
            }
            p.tasks.push_back(task);
            added += 1;
        }
        added
    }

    pub fn queue_building_task(
        &mut self,
        team: hecs::Entity,
        id: Entity,
        task: BuildingTask,
    ) -> bool {
        self.queue_building_tasks(team, &[id], task, 1) == 1
    }

    /// Cancel from the tail, including an active task if it is the last one.
    /// Refund the reserved price in full; previously completed work is lost.
    pub fn cancel_building_tasks(&mut self, team: Entity, ids: &[Entity], count: u8) {
        if self.is_eliminated(team) {
            return;
        }
        let mut ids = ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            if !self
                .entities
                .get::<&TeamMember>(id)
                .is_ok_and(|t| t.0 == team)
            {
                continue;
            }
            let kind = self.task_context(id);
            let initial_ore = self.economy_state.initial_ore;
            let Ok(p) = self.entities.query_one_mut::<&mut Production>(id) else {
                continue;
            };
            let base = match kind {
                BuildingKind::Producer { cost, .. } => cost,
                _ => BuildingTask::MakeUnit.stats().cost,
            };
            let mut refund = 0u32;
            let mut ore_refund = 0u32;
            for _ in 0..count.min(10) {
                let Some(task) = p.tasks.pop_back() else {
                    break;
                };
                refund = refund.saturating_add(task.cost(base));
                let ore = if initial_ore > 0
                    && matches!(&task.stats().action, super::AbilityAction::Technology(t) if t=="unlock_cannon")
                {
                    (initial_ore / 20).max(1)
                } else {
                    task.stats().ore_cost
                };
                ore_refund = ore_refund.saturating_add(ore);
            }
            if p.tasks.is_empty() {
                p.timer = 0;
            }
            let mut resources = self.entities.get::<&mut Resources>(team).unwrap();
            resources.0 = resources.0.saturating_add(refund);
            resources.1 = resources.1.saturating_add(ore_refund);
        }
    }

    pub(super) fn update_buildings(&mut self) {
        let mut entities: Vec<_> = self
            .entities
            .query::<(Entity, &Production)>()
            .iter()
            .map(|(id, _)| id)
            .collect();
        entities.sort_unstable();
        for entity in entities {
            let Some(source) = self.ability_source(entity) else {
                continue;
            };
            let Ok(member) = self.entities.get::<&TeamMember>(entity) else {
                continue;
            };
            let team = member.0;
            drop(member);
            if self.is_eliminated(team) {
                continue;
            }
            let context = self.task_context(entity);
            let p = self
                .entities
                .query_one_mut::<&mut Production>(entity)
                .expect("production");
            p.timer = p.timer.saturating_sub(1);
            let Some(&task) = p.tasks.front() else {
                continue;
            };
            if p.timer != 0 {
                continue;
            }
            let (min, size) = if let Some(b) = building_site(&self.entities, entity) {
                (b.min, b.size)
            } else {
                let pos = self.entities.get::<&Position>(entity).unwrap().0;
                let r = source.radius();
                (pos - SimVec2::splat(r), r * s!(2))
            };
            let (rally, rally_order) = self
                .entities
                .get::<&RallyPoint>(entity)
                .map_or((None, None), |r| (r.destination, r.order));
            let upgraded = self.entities.get::<&Upgrades>(team).is_ok_and(|u| u.speed);
            if let Some(kind) = task.unit_kind() {
                let Some(spot) = self.spawn_spot(min, size, kind.radius()) else {
                    continue;
                };
                let unit = self.spawn_typed_unit(spot, TeamMember(team), kind);
                if upgraded {
                    self.entities.get::<&mut super::Thrust>(unit).unwrap().0 *= kind
                        .stats()
                        .movement
                        .as_ref()
                        .unwrap()
                        .speed_research_multiplier;
                }
                if !kind.stats().movement.as_ref().unwrap().worker
                    && let Some(destination) = rally
                {
                    let shared = self
                        .entities
                        .query::<(Entity, &TeamMember, &RallyPoint)>()
                        .iter()
                        .filter(|(_, t, r)| t.0 == team && r.destination == Some(destination))
                        .filter_map(|(id, _, r)| {
                            r.order
                                .filter(|o| self.navigation.orders.contains_key(o))
                                .map(|o| (id, o))
                        })
                        .min_by_key(|(id, _)| *id)
                        .map(|(_, order)| order);
                    let order = if let Some(id) = rally_order
                        .filter(|id| self.navigation.orders.contains_key(id))
                        .or(shared)
                    {
                        self.entities
                            .query_one_mut::<&mut super::Tasks>(unit)
                            .unwrap()
                            .queue
                            .push_back(id);
                        self.form_up(id);
                        id
                    } else {
                        let id = self.navigation.next_order;
                        self.order([unit], destination, false);
                        id
                    };
                    self.entities
                        .query_one_mut::<&mut RallyPoint>(entity)
                        .unwrap()
                        .order = Some(order);
                }
            } else if let super::AbilityAction::Technology(name) = &task.stats().action {
                self.entities
                    .query_one_mut::<&mut Upgrades>(team)
                    .unwrap()
                    .complete(name);
            } else if let super::AbilityAction::Upgrade(target) = &task.stats().action {
                if !self.transform_unit(entity, *target) {
                    continue;
                }
                // The old production queue belongs to the old definition.
                continue;
            }
            let p = self
                .entities
                .query_one_mut::<&mut Production>(entity)
                .expect("production");
            p.tasks.pop_front();
            p.timer = p.tasks.front().map_or(0, |t| t.duration(context));
        }
    }

    fn committed_units(&self, team: Entity) -> usize {
        let alive = self
            .entities
            .query::<(&Unit, &TeamMember)>()
            .iter()
            .filter(|(_, member)| member.0 == team)
            .count();
        alive
            + self
                .entities
                .query::<(&TeamMember, &Production)>()
                .iter()
                .filter(|(t, _)| t.0 == team)
                .map(|(_, p)| p.tasks.iter().filter(|t| t.is_unit()).count())
                .sum::<usize>()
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
                        && near.iter().all(|&(q, other)| {
                            p.distance_squared(q) >= (radius + other) * (radius + other)
                        })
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
    fn task_availability_is_contextual_not_affordability() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        let enemy = game.spawn_team();
        assert!(game.place_building(team, SimVec2::from_ints(64, 64), PRODUCER));
        let id = game.buildings().next().unwrap().id;
        assert!(game.building_task_available(team, id, BuildingTask::MakeUnit));
        assert!(!game.can_queue_task(team, id, BuildingTask::MakeUnit));
        assert!(!game.building_task_available(enemy, id, BuildingTask::MakeUnit));
        assert!(!game.building_task_available(team, id, BuildingTask::MakeWorker));
        assert!(!game.building_task_available(team, id, BuildingTask::MakeCannon));
        game.set_starting_resources(team, 1000);
        game.set_starting_ore(team, 1000);
        assert!(game.queue_building_task(team, id, BuildingTask::UnlockCannon));
        assert!(!game.building_task_available(team, id, BuildingTask::UnlockCannon));
        game.cancel_building_tasks(team, &[id], 1);
        assert!(game.building_task_available(team, id, BuildingTask::UnlockCannon));
        assert!(game.queue_building_task(team, id, BuildingTask::UnlockCannon));
        for _ in 0..400 {
            game.update_buildings();
        }
        assert!(!game.building_task_available(team, id, BuildingTask::UnlockCannon));
        assert!(game.building_task_available(team, id, BuildingTask::MakeCannon));
        game.entities
            .query_one_mut::<&mut Construction>(id)
            .unwrap()
            .0 = 1;
        assert!(
            BuildingTask::ALL
                .into_iter()
                .all(|task| !game.building_task_available(team, id, task))
        );
    }

    #[test]
    fn buildings_live_and_die_in_world() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        let center = SimVec2::from_ints(64, 64);
        assert!(game.place_building(team, center, WAREHOUSE));
        let id = game.buildings().next().unwrap().id;
        let entity = id;
        assert_eq!(game.entities.query::<&Building>().iter().count(), 1);
        assert!(!game.entities.satisfies::<&Unit>(entity));

        game.entities
            .query_one_mut::<&mut Construction>(entity)
            .unwrap()
            .0 = 7;
        assert_eq!(game.building(id).unwrap().construction, 7);
        let before = game.state_hash();
        game.damage_building(id, s!(10));
        assert_ne!(before, game.state_hash());
        assert_eq!(
            game.entities.get::<&Health>(entity).unwrap().current,
            s!(291)
        );

        game.delete_buildings(team, &[id]);
        assert!(!game.entities.contains(entity));
        assert!(game.building(id).is_none());
        assert_eq!(game.entities.query::<&Building>().iter().count(), 0);
        assert!(game.can_place_building(center));
        assert!(game.place_building(team, center, WAREHOUSE));
        assert_ne!(game.buildings().next().unwrap().id, id);
        assert!(game.building(id).is_none());
    }

    #[test]
    fn producers_have_rally_points_and_teams_have_upgrades() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        game.set_starting_resources(team, 200);
        assert!(game.place_building(team, SimVec2::from_ints(64, 64), WAREHOUSE));
        assert!(game.place_building(team, SimVec2::from_ints(128, 64), PRODUCER));
        assert!(game.place_building(
            team,
            SimVec2::from_ints(224, 64),
            BuildingKind::Headquarters
        ));
        let warehouse = game.building_at(team, SimVec2::from_ints(64, 64)).unwrap();
        let producer = game.building_at(team, SimVec2::from_ints(128, 64)).unwrap();
        let hq = game.building_at(team, SimVec2::from_ints(224, 64)).unwrap();

        assert!(
            game.entities
                .satisfies::<(&Building, &Health, &TeamMember, &Footprint, &Construction)>(
                    warehouse
                )
        );
        assert!(!game.entities.satisfies::<&Production>(warehouse));
        assert!(!game.entities.satisfies::<&RallyPoint>(warehouse));
        assert!(!game.entities.satisfies::<&Upgrades>(warehouse));
        assert!(
            game.entities
                .satisfies::<(&Production, &RallyPoint)>(producer)
        );
        assert!(!game.entities.satisfies::<&Upgrades>(producer));
        assert!(game.entities.satisfies::<&Upgrades>(team));
        assert!(game.entities.satisfies::<&Production>(hq));
        assert!(!game.entities.satisfies::<&RallyPoint>(hq));
        assert!(!game.entities.satisfies::<&Upgrades>(hq));
        assert!(game.entities.satisfies::<(&Resources, &Participant)>(team));

        let unit = game.spawn_unit(SimVec2::from_ints(64, 160), TeamMember(team));
        assert_eq!(game.team_units(team), vec![unit]);
        assert!(!game.queue_building_task(team, unit, BuildingTask::MakeUnit));
        game.delete_buildings(team, &[unit]);
        assert!(game.entities.contains(unit));
        assert!(game.queue_building_task(team, hq, BuildingTask::MakeWorker));
        assert_eq!(game.entities.get::<&Resources>(team).unwrap().0, 170);
        game.delete_buildings(team, &[hq]);
        assert!(game.entities.satisfies::<&super::super::Eliminated>(team));
        assert!(!game.is_active(team));
    }

    #[test]
    fn stale_building_entity_cannot_target_replacement() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        let center = SimVec2::from_ints(64, 64);
        assert!(game.place_building(team, center, WAREHOUSE));
        let old = game.building_at(team, center).unwrap();
        game.delete_buildings(team, &[old]);
        assert!(game.place_building(team, center, WAREHOUSE));
        let new = game.building_at(team, center).unwrap();
        assert_ne!(old, new);
        game.delete_buildings(team, &[old]);
        game.damage_building(old, s!(1000));
        assert_eq!(game.building(new).unwrap().health.current, s!(300));
        assert!(game.target_info(old).is_none());
        assert!(game.target_info(new).is_some());
    }

    #[test]
    fn building_lifecycle_is_deterministic() {
        fn run() -> Vec<u64> {
            let mut game = Game::new(SimVec2::from_ints(320, 320));
            let team = game.spawn_team();
            game.set_starting_resources(team, 500);
            let center = SimVec2::from_ints(64, 64);
            assert!(game.place_building(team, center, PRODUCER));
            let first = game.building_at(team, center).unwrap();
            assert!(game.queue_building_task(team, first, BuildingTask::MakeUnit));
            let mut hashes = Vec::new();
            for tick in 0..15 {
                if tick == 6 {
                    game.delete_buildings(team, &[first]);
                    assert!(game.place_building(team, center, PRODUCER));
                    let second = game.building_at(team, center).unwrap();
                    assert!(game.queue_building_task(team, second, BuildingTask::MakeUnit));
                }
                game.update();
                hashes.push(game.state_hash());
            }
            hashes
        }
        let on = |threads| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(run)
        };
        assert_eq!(on(1), on(4));
    }

    #[test]
    fn batch_balances_and_partially_fills_queues() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        let other = game.spawn_team();
        let producer = BuildingKind::Producer {
            cost: 10,
            build_ticks: 3,
            unit_cap: 9,
        };
        for (owner, x) in [(team, 64), (team, 128), (other, 192)] {
            assert!(game.place_building(owner, SimVec2::from_ints(x, 64), producer));
        }
        let [a, b, foreign] = std::array::from_fn(|i| game.buildings().nth(i).unwrap().id);
        game.set_starting_resources(team, 75);
        assert_eq!(
            game.queue_building_tasks(
                team,
                &[foreign, b, a, b, Entity::DANGLING],
                BuildingTask::MakeUnit,
                10
            ),
            7
        );
        assert_eq!(game.building(a).unwrap().tasks.len(), 4);
        assert_eq!(game.building(b).unwrap().tasks.len(), 3);
        assert_eq!(game.building(foreign).unwrap().tasks.len(), 0);
        assert_eq!(game.resources(team), 5);
        game.set_starting_resources(team, 100);
        assert_eq!(
            game.queue_building_tasks(team, &[b, a], BuildingTask::MakeUnit, 10),
            2
        );
        assert_eq!(game.building(a).unwrap().tasks.len(), 5);
        assert_eq!(game.building(b).unwrap().tasks.len(), 4);
        assert_eq!(game.resources(team), 80);
        assert_eq!(
            game.queue_building_tasks(team, &[a, b], BuildingTask::MakeUnit, 10),
            0
        );
    }

    #[test]
    fn warehouse_has_no_passive_income() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        assert!(game.place_building(team, SimVec2::from_ints(64, 64), WAREHOUSE));
        for _ in 0..50 {
            game.update();
        }
        assert_eq!(game.resources(team), 0);
    }

    #[test]
    fn simultaneous_blueprints_charge_only_valid_placement() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let a = game.spawn_team();
        let b = game.spawn_team();
        game.set_starting_resources(a, 250);
        game.set_starting_resources(b, 250);
        let point = SimVec2::from_ints(64, 64);
        for team in [a, b] {
            game.queue_next_command(super::super::Command::PlaceBuilding {
                team,
                center: point,
                kind: BuildingType::Warehouse,
            })
            .unwrap();
        }
        game.update();
        assert_eq!(game.buildings().len(), 1);
        assert_eq!(game.buildings().next().unwrap().construction, 100);
        assert_eq!(game.resources(a), 170);
        assert_eq!(game.resources(b), 250);
    }

    #[test]
    fn placement_rejects_walls_edges_units_and_invalid_teams() {
        let mut game = Game::new(SimVec2::from_ints(324, 324));
        let team = game.spawn_team();
        let other = game.spawn_team();
        let center = SimVec2::from_ints(64, 64);
        assert!(game.can_place_building(center));
        assert_eq!(
            game.building_min(SimVec2::from_ints(67, 69)),
            SimVec2::from_ints(48, 48)
        );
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
        let id = game.buildings().next().unwrap().id;
        for _ in 0..50 {
            game.update();
        }
        assert_eq!(units(&game), 0);
        assert_eq!(game.resources(team), 20);
        assert!(!game.queue_building_task(team, id, BuildingTask::MakeUnit));
        game.damage_building(id, s!(501));
        assert!(game.building(id).is_none());
        assert!(game.can_place_building(center));
        assert!(game.navigation.map_dirty);
        assert!(game.place_building(team, center, PRODUCER));
        assert_ne!(game.buildings().next().unwrap().id, id);
        assert!(!game.queue_building_task(team, id, BuildingTask::MakeUnit));
        for _ in 0..50 {
            game.update();
        }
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
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let a = game.spawn_team();
        let b = game.spawn_team();
        for (team, x) in [(a, 64), (b, 256)] {
            assert!(game.place_building(
                team,
                SimVec2::from_ints(x, 64),
                BuildingKind::Headquarters
            ));
        }
        let id = game.buildings().nth(1).unwrap().id;
        assert_eq!(
            game.building(id).unwrap().footprint(),
            Building::size() * s!(2)
        );
        let min = game.building(id).unwrap().min;
        game.delete_buildings(a, &[id]);
        assert!(game.building(id).is_some());
        game.damage_building(id, s!(2003));
        assert!(game.building(id).is_none());
        assert_eq!(game.winner(), Some(a));
        assert!(game.match_finished());
        assert!(game.map.is_open(game.map.tiles.position_to_tile(min)));
    }

    #[test]
    fn upgrades_and_shared_rally() {
        let mut g = Game::new(SimVec2::from_ints(320, 320));
        let team = g.spawn_team();
        g.set_starting_resources(team, 3000);
        g.set_starting_ore(team, 1000);
        for x in [64, 128] {
            assert!(g.place_building(
                team,
                SimVec2::from_ints(x, 64),
                BuildingKind::Producer {
                    cost: 20,
                    build_ticks: 3,
                    unit_cap: 20
                }
            ));
        }
        let a = g.buildings().next().unwrap().id;
        let b = g.buildings().nth(1).unwrap().id;
        assert!(!g.can_queue_task(team, a, BuildingTask::MakeCannon));
        assert!(g.queue_building_task(team, a, BuildingTask::UpgradeSpeed));
        assert!(g.queue_building_task(team, b, BuildingTask::UnlockCannon));
        for _ in 0..400 {
            g.update();
        }
        assert!(g.building(a).unwrap().speed_upgrade);
        assert!(g.building(b).unwrap().cannon_unlocked);
        g.set_rally(team, &[a, b], SimVec2::from_ints(200, 200));
        assert_eq!(
            g.queue_building_tasks(team, &[a, b], BuildingTask::MakeUnit, 2),
            2
        );
        for _ in 0..6 {
            g.update();
        }
        let units: Vec<_> = g
            .entities
            .query::<(hecs::Entity, &super::super::Tasks)>()
            .iter()
            .map(|(id, t)| (id, t.queue[0]))
            .collect();
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].1, units[1].1);
        assert!(
            units
                .iter()
                .any(|(id, _)| (g.unit_speed(*id).unwrap() - s!(30)).abs() < s!(0.01))
        );
        assert!(g.queue_building_task(team, b, BuildingTask::MakeCannon));
    }

    #[test]
    fn first_worker_builds_hq_even_with_full_cargo_and_trains_replacement() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        game.set_starting_resources(team, 250);
        game.entities.insert_one(team, Participant).unwrap();
        let worker = game.spawn_worker(SimVec2::from_ints(100, 64), TeamMember(team));
        game.entities
            .get::<&mut super::super::Worker>(worker)
            .unwrap()
            .cargo = 20;
        let hq = BuildingType::Headquarters;
        assert!(game.buy_building(team, SimVec2::from_ints(64, 64), hq));
        assert!(!game.buy_building(team, SimVec2::from_ints(224, 64), hq));
        let id = game.buildings().next().unwrap().id;
        assert_eq!(
            game.building(id).unwrap().footprint(),
            Building::size() * s!(2)
        );
        for _ in 0..180 {
            game.update();
        }
        assert_eq!(game.building(id).unwrap().construction, 0);
        assert!(game.is_active(team));
        assert!(game.can_queue_task(team, id, BuildingTask::MakeWorker));
        assert_eq!(
            game.queue_building_tasks(team, &[id], BuildingTask::MakeWorker, 1),
            1
        );
        for _ in 0..80 {
            game.update();
        }
        assert_eq!(
            game.entities
                .query::<&super::super::Worker>()
                .iter()
                .count(),
            2
        );
    }
}
