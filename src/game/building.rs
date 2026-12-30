//! Static buildings. Their footprint is wall tiles, so pathing, collision and
//! shots treat them as walls. They cannot be damaged.

use std::hash::{Hash, Hasher};

use crate::{
    map::{TILE_SIZE, Tile},
    s,
    sim_math::*,
};

use super::{Collider, Game, Position, Team, TeamMember, Unit};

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
    Gatherer,
    Producer,
}

impl BuildingType {
    pub fn kind(self, unit_cap: u32) -> BuildingKind {
        match self {
            Self::Gatherer => BuildingKind::Gatherer { amount: 25, interval: 100 },
            Self::Producer => BuildingKind::Producer { cost: 10, build_ticks: 40, unit_cap },
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Gatherer => "Gatherer",
            Self::Producer => "Producer",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum BuildingKind {
    /// Adds `amount` to the team's resources every `interval` ticks
    Gatherer { amount: u32, interval: u32 },
    /// Spends `cost` and builds a unit in `build_ticks`, unless the team already
    /// has `unit_cap` units
    Producer {
        cost: u32,
        build_ticks: u32,
        unit_cap: u32,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Building {
    pub team: hecs::Entity,
    pub kind: BuildingKind,
    /// Corner with the smallest coordinates
    pub min: SimVec2,
    /// Ticks until the next payout or unit
    timer: u32,
    /// A unit is paid for and not spawned yet
    building: bool,
}

impl Building {
    pub fn size() -> SimScalar {
        TILE_SIZE * SimScalar::strict_from_num(SIZE_TILES)
    }

    pub(super) fn hash_state(&self, hash: &mut impl Hasher) {
        self.team.to_bits().get().hash(hash);
        match self.kind {
            BuildingKind::Gatherer { amount, interval } => {
                (0u8, amount, interval).hash(hash);
            }
            BuildingKind::Producer {
                cost,
                build_ticks,
                unit_cap,
            } => (1u8, cost, build_ticks, unit_cap).hash(hash),
        }
        self.min.x.to_bits().hash(hash);
        self.min.y.to_bits().hash(hash);
        self.timer.hash(hash);
        self.building.hash(hash);
    }
}

impl Game {
    pub fn buildings(&self) -> &[Building] {
        &self.buildings
    }

    pub fn resources(&self, team: hecs::Entity) -> u32 {
        self.resources.get(&team).copied().unwrap_or(0)
    }

    /// Corner of the same tile-aligned footprint used by placement and preview.
    pub fn building_min(&self, center: SimVec2) -> SimVec2 {
        let half = SimVec2::splat(Building::size() / s!(2));
        self.map.tiles.tile_to_position(self.map.tiles.position_to_tile(center - half))
    }

    /// Reject walls, partial edge tiles and any intersecting unit collider.
    pub fn can_place_building(&self, center: SimVec2) -> bool {
        if !center.in_world_range() { return false; }
        let min = self.building_min(center);
        let max = min + SimVec2::splat(Building::size());
        if min.x < s!(0) || min.y < s!(0) || max.x > self.map_border.x || max.y > self.map_border.y {
            return false;
        }
        let first = self.map.tiles.position_to_tile(min);
        if !(0..SIZE_TILES).all(|y| (0..SIZE_TILES).all(|x| self.map.is_open(first + ivec2(x, y)))) {
            return false;
        }
        self.entities.query::<(&Position, &Collider)>().iter().all(|(pos, col)| {
            let nearest = pos.0.clamp(min, max);
            let d = pos.0 - nearest;
            d.x.abs() >= col.radius || d.y.abs() >= col.radius
                || d.length_squared() >= col.radius * col.radius
        })
    }

    /// Places a building if its owner and footprint are valid.
    pub fn place_building(
        &mut self,
        team: hecs::Entity,
        center: SimVec2,
        kind: BuildingKind,
    ) -> bool {
        if self.entities.get::<&Team>(team).is_err() || !self.can_place_building(center) {
            return false;
        }
        let first = self.map.tiles.position_to_tile(self.building_min(center));
        let tiles = || {
            (0..SIZE_TILES)
                .flat_map(move |y| (0..SIZE_TILES).map(move |x| first + ivec2(x, y)))
        };
        for tile in tiles() {
            let i = self.map.tiles.tile_to_index(tile).expect("open tile");
            self.map.tiles[i] = Tile::Wall;
        }
        self.map_dirty = true;

        let timer = match kind {
            BuildingKind::Gatherer { interval, .. } => interval,
            BuildingKind::Producer { .. } => 0,
        };
        self.buildings.push(Building {
            team,
            kind,
            min: self.map.tiles.tile_to_position(first),
            timer,
            building: false,
        });
        true
    }

    /// Whether a building stands on the tile under `position`
    pub(super) fn is_built_on(&self, position: SimVec2) -> bool {
        let tile = self.map.tiles.position_to_tile(position);
        self.buildings.iter().any(|b| {
            let d = tile - self.map.tiles.position_to_tile(b.min);
            (0..SIZE_TILES).contains(&d.x) && (0..SIZE_TILES).contains(&d.y)
        })
    }

    /// Buildings act in the order they were placed
    pub(super) fn update_buildings(&mut self) {
        for i in 0..self.buildings.len() {
            let mut b = self.buildings[i];
            b.timer = b.timer.saturating_sub(1);
            match b.kind {
                BuildingKind::Gatherer { amount, interval } => {
                    if b.timer == 0 {
                        let total = self.resources.entry(b.team).or_default();
                        *total = total.saturating_add(amount);
                        b.timer = interval;
                    }
                }
                BuildingKind::Producer {
                    cost,
                    build_ticks,
                    unit_cap,
                } => {
                    if !b.building
                        && self.resources(b.team) >= cost
                        && self.committed_units(b.team) < unit_cap as usize
                    {
                        *self.resources.entry(b.team).or_default() -= cost;
                        b.building = true;
                        b.timer = build_ticks;
                    }
                    // with no free spot the unit waits
                    if b.building
                        && b.timer == 0
                        && let Some(spot) = self.spawn_spot(b.min)
                    {
                        self.spawn_unit(spot, TeamMember(b.team));
                        b.building = false;
                    }
                }
            }
            self.buildings[i] = b;
        }
    }

    /// Units a team has, plus the ones being built
    fn committed_units(&self, team: hecs::Entity) -> usize {
        let alive = self
            .entities
            .query::<(&Unit, &TeamMember)>()
            .iter()
            .filter(|(_, member)| member.0 == team)
            .count();
        let queued = self
            .buildings
            .iter()
            .filter(|b| b.team == team && b.building)
            .count();
        alive + queued
    }

    /// The first free spot around the footprint at `min`, closest ring first
    fn spawn_spot(&self, min: SimVec2) -> Option<SimVec2> {
        let near: Vec<SimVec2> = {
            let reach = SPAWN_STEP * SimScalar::strict_from_num(SPAWN_RINGS + 1);
            let lo = min - SimVec2::splat(reach);
            let hi = min + SimVec2::splat(Building::size() + reach);
            self.entities
                .query::<(&Unit, &Position)>()
                .iter()
                .map(|(_, pos)| pos.0)
                .filter(|p| p.x > lo.x && p.y > lo.y && p.x < hi.x && p.y < hi.y)
                .collect()
        };
        let r = SimVec2::splat(SPAWN_RADIUS);
        let gap = SPAWN_RADIUS + SPAWN_RADIUS;
        let cells = (Building::size() / SPAWN_STEP).to_num::<i32>();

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
                        && self.map.collide(p, SPAWN_RADIUS) == p
                        && near.iter().all(|&q| p.distance_squared(q) >= gap * gap)
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GATHERER: BuildingKind = BuildingKind::Gatherer {
        amount: 10,
        interval: 5,
    };
    const PRODUCER: BuildingKind = BuildingKind::Producer {
        cost: 10,
        build_ticks: 3,
        unit_cap: 2,
    };

    fn units(game: &Game) -> usize {
        game.entities.query::<&Unit>().iter().count()
    }

    #[test]
    fn gathers_on_interval_and_produces_up_to_the_cap() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        assert!(game.place_building(team, SimVec2::from_ints(64, 64), GATHERER));
        for _ in 0..4 {
            game.update();
        }
        assert_eq!(game.resources(team), 0);
        game.update();
        assert_eq!(game.resources(team), 10);

        assert!(game.place_building(team, SimVec2::from_ints(160, 160), PRODUCER));
        for _ in 0..100 {
            game.update();
        }
        assert_eq!(units(&game), 2);
        // 21 payouts, two units paid for
        assert_eq!(game.resources(team), 190);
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
        assert!(!game.place_building(unit, SimVec2::from_ints(160, 160), GATHERER));
        game.entities.despawn(unit).unwrap();
        assert!(game.place_building(team, center, GATHERER));
        assert!(!game.can_place_building(center));
    }

    #[test]
    fn simultaneous_placement_is_ordered_and_uses_configured_types() {
        use super::super::Command;

        let mut game = Game::new(SimVec2::from_ints(320, 320));
        game.building_unit_cap = 2;
        let a = game.spawn_team();
        let b = game.spawn_team();
        let center = SimVec2::from_ints(64, 64);
        let producer_center = SimVec2::from_ints(160, 160);
        for (team, center, kind) in [
            (a, center, BuildingType::Gatherer),
            (b, center, BuildingType::Producer),
            (a, producer_center, BuildingType::Producer),
        ] {
            game.queue_next_command(Command::PlaceBuilding { team, center, kind }).unwrap();
        }
        assert!(game.buildings().is_empty());
        game.update();
        assert_eq!(game.buildings().len(), 2);
        assert!(game.buildings().iter().all(|building| building.team == a));
        assert!(matches!(game.buildings()[1].kind, BuildingKind::Producer { unit_cap: 2, .. }));
        for _ in 0..250 { game.update(); }
        assert_eq!(units(&game), 2);
    }

    #[test]
    fn footprint_is_solid_and_cannot_be_erased() {
        let mut game = Game::new(SimVec2::from_ints(320, 320));
        let team = game.spawn_team();
        let center = SimVec2::from_ints(64, 64);
        assert!(game.place_building(team, center, GATHERER));
        assert!(!game.place_building(team, center, GATHERER));
        game.set_tile(center, Tile::Open);
        assert!(game.map.is_wall(game.map.tiles.position_to_tile(center)));
    }
}
