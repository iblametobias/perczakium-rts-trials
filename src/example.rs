//! The demo scenario shared by the binaries: the test unit, the test world and its starting config

use crate::{
    game::{
        Attack, BuildingType, Collider, Command, Game, Health, KineticBody, Mass, Position, PreviousPosition,
        Ranged, Resistance, Rotation, Tasks, TeamMember, Thrust, Unit, Velocity, VisionRange, Weapons,
    },
    map::Tile,
    s,
    sim_math::{SimScalar, SimVec2},
};

// Original acceleration law: -ln(1 - 0.95) / 0.5 = 2 ln(20).
// Precomputed decimal constant, quantized directly to Q48.16.
const TEST_UNIT_MASS: Mass = Mass(s!(1));
pub const TEST_UNIT_SPEED: SimScalar = s!(20);
pub(crate) const TEST_UNIT_RESISTANCE: SimScalar = s!(5.99146454710798198687);
pub(crate) const TEST_UNIT_COLLIDER: Collider = Collider { radius: s!(1.6) };

pub const TEST_UNIT_HEALTH: Health = Health::full(s!(100));
pub const TEST_UNIT_WEAPONS: Weapons = Weapons::new(
    Some(Attack {
        damage: s!(8),
        reload: 10,
        min_range: s!(0),
        range: s!(1),
    }),
    Some(Ranged {
        attack: Attack {
            damage: s!(5),
            reload: 30,
            min_range: s!(4),
            range: s!(40),
        },
        speed: s!(80),
        radius: s!(0.4),
        ttl: 12,
    }),
);

pub const CANNON_WEAPONS: Weapons = Weapons::new(None, Some(Ranged {
        attack: Attack { damage: s!(35), reload: 60, min_range: s!(200), range: s!(400) },
        speed: s!(400), radius: s!(0.4), ttl: 30,
    })).with_splash();

pub(crate) fn test_unit_builder(pos: SimVec2, team: TeamMember) -> hecs::EntityBuilder {
    let mut builder = hecs::EntityBuilder::new();
    builder
        .add(Unit)
        .add(crate::game::UnitKind::Infantry)
        .add(VisionRange(crate::game::UnitKind::Infantry.vision_range()))
        .add_bundle(KineticBody {
            c_position: Position(pos),
            p_position: PreviousPosition(pos),
            c_velocity: Velocity::default(),
            mass: TEST_UNIT_MASS,
        })
        .add(TEST_UNIT_COLLIDER)
        .add(Tasks::default())
        .add(Rotation::default())
        .add_bundle((
            Thrust(TEST_UNIT_RESISTANCE.strict_mul(TEST_UNIT_SPEED)),
            Resistance(TEST_UNIT_RESISTANCE),
        ))
        .add(team)
        .add(TEST_UNIT_HEALTH)
        .add(TEST_UNIT_WEAPONS);

    builder
}

pub const TEAM_COUNT: usize = 4;
pub fn fresh_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64
}

/// Map size the walls and spawn points are laid out for
const BASE_WIDTH: i32 = 1920;
const BASE_HEIGHT: i32 = 1080;
/// `(min_x, min_y, max_x, max_y)` on the base map
const WALLS: [(i32, i32, i32, i32); 3] = [
    (944, 272, 976, 808),
    (400, 528, 760, 552),
    (1160, 528, 1520, 552),
];
/// Distance of each team's spawn from its corner, on the base map
const SPAWN_INSET: i32 = 240;
const UNIT_SPACING: SimScalar = s!(4);
/// Teams that fight each other in the opening battle: the top two, the bottom two
const BATTLES: [[usize; 2]; 2] = [[0, 3], [2, 1]];
/// Which team's spawn each team heads for, one row per task
const TASK_ROTATIONS: [[usize; TEAM_COUNT]; TEAM_COUNT] =
    [[0, 1, 2, 3], [1, 0, 3, 2], [2, 3, 0, 1], [3, 2, 1, 0]];

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub width: i32,
    pub height: i32,
    /// Half the per-team population cap; also the army size in the stress fixture.
    pub units_per_team: i32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            width: BASE_WIDTH,
            height: BASE_HEIGHT,
            units_per_team: 400,
        }
    }
}

pub struct TestWorld {
    pub game: Game,
    pub border: SimVec2,
    pub teams: [hecs::Entity; TEAM_COUNT],
    /// Each team's units, in spawn order
    pub units: [Vec<hecs::Entity>; TEAM_COUNT],
    spawns: [SimVec2; TEAM_COUNT],
    /// Where each team is sent to fight
    front: [SimVec2; TEAM_COUNT],
    task: usize,
}

impl TestWorld {
    /// Normal match: bases and resources, no pre-spawned armies or opening orders.
    pub fn new(config: Config) -> Self {
        Self::with_players(config, TEAM_COUNT, fresh_seed())
    }

    /// Seeded fixture for simulation and networking stress tests.
    pub fn with_starting_units(config: Config) -> Self {
        Self::create(config, true, TEAM_COUNT, 0)
    }

    pub fn with_players(config: Config, players: usize, seed: u64) -> Self {
        assert!((1..=TEAM_COUNT).contains(&players));
        Self::create(config, false, players, seed)
    }

    fn create(config: Config, start_with_units: bool, players: usize, seed: u64) -> Self {
        // Rounds to the nearest unit
        let scale =
            |value: i32, size: i32, base: i32| ((value * size + base / 2) / base).clamp(0, size);
        let point = |x, y| {
            SimVec2::from_ints(
                scale(x, config.width, BASE_WIDTH),
                scale(y, config.height, BASE_HEIGHT),
            )
        };

        let border = SimVec2::from_ints(config.width, config.height);
        let mut game = Game::new(border);

        if start_with_units { for (min_x, min_y, max_x, max_y) in WALLS {
            game.map
                .fill_rect(point(min_x, min_y), point(max_x, max_y), Tile::Wall);
        }}

        let pos = point(SPAWN_INSET, SPAWN_INSET);
        let spawns = [
            pos,
            border - pos,
            SimVec2::new(pos.x, border.y - pos.y),
            SimVec2::new(border.x - pos.x, pos.y),
        ];

        let teams: [hecs::Entity; TEAM_COUNT] = std::array::from_fn(|_| game.spawn_team());

        if !start_with_units { crate::game::terrain::generate(&mut game.map, seed, &spawns[..players]); }
        for &team in &teams[..players] {
            game.set_starting_resources(team, 250);
            if !start_with_units { game.entities.insert_one(team, crate::game::Participant).unwrap(); }
        }
        let mut hq_centers = spawns;
        if !start_with_units {
            let kind = BuildingType::Headquarters;
            for i in 0..players {
                assert!(game.place_building(teams[i], spawns[i], kind.kind(game.building_unit_cap)), "HQ spawn blocked");
                hq_centers[i] = game.building_min_kind(spawns[i], kind) + SimVec2::splat(kind.footprint() / s!(2));
            }
        }
        let count = if start_with_units { config.units_per_team.max(0) } else { 0 };
        game.building_unit_cap = 2 * config.units_per_team.max(1) as u32;
        let width = count.isqrt().max(1);
        let height = count / width;
        let block_center = if count == 0 { SimVec2::ZERO } else { SimVec2::from_ints(width - 1, height - 1) * UNIT_SPACING / s!(2) };
        let units = std::array::from_fn(|team| {
            if !start_with_units {
                return if team < players {
                    let center = hq_centers[team];
                    let direction = (border / s!(2) - center).normalize_or_zero();
                    vec![game.spawn_worker(center + direction * s!(64), TeamMember(teams[team]))]
                } else { Vec::new() };
            }
            (0..count)
                .map(|i| {
                    let position = SimVec2::from_ints(i % width, i / width) * UNIT_SPACING
                        - block_center
                        + spawns[team];
                    game.spawn_unit(position, TeamMember(teams[team]))
                })
                .collect()
        });

        // behind each starting block, towards the side of the map
        let warehouse = BuildingType::Warehouse.kind(game.building_unit_cap);
        let producer = BuildingType::Producer.kind(game.building_unit_cap);
        let margin = SimScalar::strict_from_num(24);
        for (team, spawn) in teams.into_iter().zip(spawns).take(if start_with_units { players } else { 0 }) {
            let x = if spawn.x < border.x / s!(2) {
                (spawn.x - block_center.x - margin).max(margin)
            } else {
                (spawn.x + block_center.x + margin).min(border.x - margin)
            };
            for (dy, kind) in [(-margin, warehouse), (margin, producer)] {
                // left out if a wall is in the way
                game.place_building(team, SimVec2::new(x, spawn.y + dy), kind);
            }
        }

        if !start_with_units { game.generate_deposits(seed, &hq_centers[..players]); }

        // both teams of a pair are sent to the same point, so they run into each other
        let mut front = spawns;
        for [left, right] in BATTLES {
            let middle = SimVec2::new(border.x / s!(2), spawns[left].y);
            front[left] = middle;
            front[right] = middle;
        }

        let mut world = Self {
            game,
            border,
            teams,
            units,
            spawns,
            front,
            task: 0,
        };
        if start_with_units { world.send_teams(); }
        world
    }

    /// The actual tile-snapped HQ centre, for client camera initialization.
    pub fn headquarters_center(&self, player: usize) -> Option<SimVec2> {
        let team = *self.teams.get(player)?;
        self.game.buildings().find(|b| b.team == team && b.building_type() == BuildingType::Headquarters)
            .map(|b| b.min + SimVec2::splat(b.footprint() / s!(2)))
    }

    /// Sends every team on to its next target: the battle, then each rotation
    pub fn cycle_tasks(&mut self) {
        self.task = (self.task + 1) % (TASK_ROTATIONS.len() + 1);
        self.send_teams();
    }

    fn send_teams(&mut self) {
        let destinations = match self.task.checked_sub(1) {
            None => self.front,
            Some(rotation) => TASK_ROTATIONS[rotation].map(|target| self.spawns[target]),
        };

        for (team, destination) in self.teams.into_iter().zip(destinations) {
            self.game
                .queue_next_command(Command::SetTeamTask { team, destination })
                .expect("queue team task");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_matches_match_seed_and_only_spawn_participants() {
        let config = Config::default();
        let a = TestWorld::with_players(config, 2, 12345);
        let b = TestWorld::with_players(config, 2, 12345);
        let c = TestWorld::with_players(config, 2, 54321);
        assert_eq!(a.game.state_hash(), b.game.state_hash());
        assert_ne!(a.game.state_hash(), c.game.state_hash());
        assert_eq!(a.game.buildings().len(), 2);
        assert_eq!(a.game.entities.query::<&crate::game::Worker>().iter().count(), 2);
        for &team in &a.teams[..2] { assert!(a.game.is_active(team)); }
        assert!(!a.game.match_finished());
        for &team in &a.teams[2..] {
            assert_eq!(a.game.resources(team), 0);
            assert!(!a.game.is_active(team));
        }
        assert!(a.game.buildings().all(|b| a.teams[..2].contains(&b.team)));
    }

    #[test]
    fn normal_matches_start_with_one_worker_and_hq() {
        let mut world = TestWorld::new(Config::default());
        assert!(world.units.iter().all(|units| units.len() == 1));
        assert_eq!(world.game.entities.query::<&Unit>().iter().count(), TEAM_COUNT);
        assert_eq!(world.game.entities.query::<&crate::game::Worker>().iter().count(), TEAM_COUNT);
        assert_eq!(world.game.buildings().len(), TEAM_COUNT);
        assert_eq!(world.game.building_unit_cap, 800);
        for team in world.teams { assert_eq!(world.game.resources(team), 250); }
        for _ in 0..50 { world.game.update(); }
        assert_eq!(world.game.entities.query::<&Unit>().iter().count(), TEAM_COUNT);
        assert!(!world.game.match_finished());
    }

    #[test]
    fn ore_veins_connect_all_starting_bases() {
        for (width, height, players, seed) in [
            (960, 544, 4, 1),
            (544, 960, 3, 12345),
            (1920, 1080, 2, 54321),
            (1360, 768, 1, 2026),
        ] {
            let world = TestWorld::with_players(Config { width, height, units_per_team: 25 }, players, seed);
            let game = &world.game;
            let deposits = game.deposits();
            let map = &game.map;
            assert!(deposits.iter().any(|d| d.remaining >= 320));
            for i in 0..players {
                let hq = world.headquarters_center(i).unwrap();
                let building = game.buildings().find(|b| b.team == world.teams[i]).unwrap();
                assert_eq!(building.construction, 0);
                assert_eq!(building.building_type(), BuildingType::Headquarters);
                assert_eq!(hq, building.min + SimVec2::splat(building.footprint() / s!(2)));
                let worker = game.entities.get::<&Position>(world.units[i][0]).unwrap().0;
                assert_eq!(map.collide(worker, s!(3)), worker);
                assert!(deposits.iter().any(|d| d.position.distance(worker) <= s!(48) && d.remaining == 80));
                let reachable = map.reachable(map.tiles.position_to_tile(worker));
                for deposit in deposits {
                    assert!(reachable[map.tiles.position_to_index(deposit.position).unwrap()]);
                    assert_eq!(map.collide(deposit.position, s!(3)), deposit.position);
                }
            }

            // Follow adjacent ore nodes to ensure no vein is isolated.
            let mut seen = vec![false; deposits.len()];
            let mut queue = vec![0];
            seen[0] = true;
            let mut head = 0;
            while let Some(&i) = queue.get(head) {
                head += 1;
                for (j, d) in deposits.iter().enumerate() {
                    if !seen[j] && d.position.distance_squared(deposits[i].position) <= s!(24) * s!(24) {
                        seen[j] = true;
                        queue.push(j);
                    }
                }
            }
            assert!(seen.iter().all(|&b| b), "disconnected veins: {width}x{height}, seed {seed}");
        }
    }

    #[test]
    fn completed_hq_keeps_player_active_after_worker_loss() {
        let mut world = TestWorld::with_players(Config::default(), 2, 12345);
        world.game.entities.despawn(world.units[0][0]).unwrap();
        world.game.update();
        assert_eq!(world.game.winner(), None);
        assert!(world.game.is_active(world.teams[0]));
    }

}
