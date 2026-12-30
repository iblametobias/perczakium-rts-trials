//! The demo scenario shared by the binaries: the test unit, the test world and its starting config

use crate::{
    game::{
        Attack, BuildingKind, Collider, Command, Game, Health, KineticBody, Mass, Position, PreviousPosition,
        Ranged, Resistance, Tasks, TeamMember, Thrust, Unit, Velocity, Weapons,
    },
    map::Tile,
    s,
    sim_math::{SimScalar, SimVec2},
};

// Original acceleration law: -ln(1 - 0.95) / 0.5 = 2 ln(20).
// Precomputed decimal constant, quantized directly to Q48.16.
const TEST_UNIT_MASS: Mass = Mass(s!(1));
pub(crate) const TEST_UNIT_SPEED: SimScalar = s!(20);
const TEST_UNIT_RESISTANCE: SimScalar = s!(5.99146454710798198687);
pub(crate) const TEST_UNIT_COLLIDER: Collider = Collider { radius: s!(1.6) };

const TEST_UNIT_HEALTH: Health = Health::full(s!(100));
const TEST_UNIT_WEAPONS: Weapons = Weapons::new(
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

pub(crate) fn test_unit_builder(pos: SimVec2, team: TeamMember) -> hecs::EntityBuilder {
    let mut builder = hecs::EntityBuilder::new();
    builder
        .add(Unit)
        .add_bundle(KineticBody {
            c_position: Position(pos),
            p_position: PreviousPosition(pos),
            c_velocity: Velocity::default(),
            mass: TEST_UNIT_MASS,
        })
        .add(TEST_UNIT_COLLIDER)
        .add(Tasks::default())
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
const GATHERER: BuildingKind = BuildingKind::Gatherer {
    amount: 25,
    interval: 100,
};
const UNIT_COST: u32 = 10;
const UNIT_BUILD_TICKS: u32 = 40;
/// Teams that fight each other in the opening battle: the top two, the bottom two
const BATTLES: [[usize; 2]; 2] = [[0, 3], [2, 1]];
/// Which team's spawn each team heads for, one row per task
const TASK_ROTATIONS: [[usize; TEAM_COUNT]; TEAM_COUNT] =
    [[0, 1, 2, 3], [1, 0, 3, 2], [2, 3, 0, 1], [3, 2, 1, 0]];

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub width: i32,
    pub height: i32,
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
    /// Builds the map, spawns the teams and queues their first task
    pub fn new(config: Config) -> Self {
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

        for (min_x, min_y, max_x, max_y) in WALLS {
            game.map
                .fill_rect(point(min_x, min_y), point(max_x, max_y), Tile::Wall);
        }

        let pos = point(SPAWN_INSET, SPAWN_INSET);
        let spawns = [
            pos,
            border - pos,
            SimVec2::new(pos.x, border.y - pos.y),
            SimVec2::new(border.x - pos.x, pos.y),
        ];

        let teams: [hecs::Entity; TEAM_COUNT] = std::array::from_fn(|_| game.spawn_team());

        let count = config.units_per_team;
        let width = count.isqrt().max(1);
        let height = count / width;
        let block_center = SimVec2::from_ints(width - 1, height - 1) * UNIT_SPACING / s!(2);
        let units = std::array::from_fn(|team| {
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
        let producer = BuildingKind::Producer {
            cost: UNIT_COST,
            build_ticks: UNIT_BUILD_TICKS,
            unit_cap: 2 * count.max(0) as u32,
        };
        let margin = SimScalar::strict_from_num(24);
        for (team, spawn) in teams.into_iter().zip(spawns) {
            let x = if spawn.x < border.x / s!(2) {
                (spawn.x - block_center.x - margin).max(margin)
            } else {
                (spawn.x + block_center.x + margin).min(border.x - margin)
            };
            for (dy, kind) in [(-margin, GATHERER), (margin, producer)] {
                // left out if a wall is in the way
                game.place_building(team, SimVec2::new(x, spawn.y + dy), kind);
            }
        }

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
        world.send_teams();
        world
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
