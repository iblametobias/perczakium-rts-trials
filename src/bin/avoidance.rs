//! How fast groups get through mazes with chokes and several routes.
//! Lower arrival ticks mean better crowd avoidance.
//!
//! cargo run --release --bin avoidance
//!     compares no avoidance, speed-only weights and the defaults
//! cargo run --release --bin avoidance -- slow=4,cost=2 directional=0 ...
//!     scores the given configs, one worker per core
//!
//! Keys: directional, occupancy, slow, opposing, gamma, cost, max.
//! The score is the mean arrival tick relative to no avoidance, as a geometric
//! mean over scenarios and seeds. Set SEEDS=2,3 or SCENARIOS=blocks,main to change them.
//! Scenarios: blocks, gates, oneway, cross, main (the game's map, slow), and a
//! "-head" suffix for head-on orders. NOBASE=1 scores against the first config instead.
//! A run ends once DONE percent of the units (default 98) have arrived.

use std::{
    env,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use perczakium_rts_trials::{
    game::{Command, CrowdParams, Game, Position, TeamMember, Weapons},
    map::Tile,
    s,
    sim_math::{SimScalar, SimVec2},
};

const DEFAULT_SCENARIOS: &str = "blocks,gates,oneway,cross";
/// The run stops once this share of the units has arrived
const DONE_PERCENT: usize = 98;

struct Scenario {
    size: (i32, i32),
    walls: Vec<[i32; 4]>,
    /// spawn center, destination
    teams: Vec<((i32, i32), (i32, i32))>,
    units_per_team: i32,
    tick_limit: usize,
}

/// Four corners, each team heading to the opposite one
fn corners(w: i32, h: i32, inset: (i32, i32)) -> Vec<((i32, i32), (i32, i32))> {
    let (x, y) = inset;
    let p = [(x, y), (w - x, h - y), (x, h - y), (w - x, y)];
    (0..4).map(|i| (p[i], p[i ^ 1])).collect()
}

fn scenario(name: &str) -> Scenario {
    // "-head" sends the two sides straight at each other instead of diagonally
    if let Some(base) = name.strip_suffix("-head") {
        let mut s = scenario(base);
        let spawns: Vec<_> = s.teams.iter().map(|t| t.0).collect();
        // corner order is top left, bottom right, bottom left, top right
        s.teams = [(0, 3), (3, 0), (2, 1), (1, 2)]
            .map(|(a, b)| (spawns[a], spawns[b]))
            .to_vec();
        return s;
    }

    let mut s = Scenario {
        size: (960, 540),
        walls: Vec::new(),
        teams: corners(960, 540, (88, 72)),
        units_per_team: 300,
        tick_limit: 3000,
    };
    match name {
        // city blocks with streets of uneven width
        "blocks" => {
            let mut seed = 7u32;
            let mut next = |n: u32| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 16) % n
            };
            for column in 0..5 {
                for row in 0..4 {
                    let (x, y) = (184 + column * 120, 24 + row * 128);
                    let w = 120 - [16, 32, 48, 64][next(4) as usize];
                    let h = 128 - [24, 40, 56, 72][next(4) as usize];
                    s.walls.push([x, y, x + w, y + h]);
                }
            }
        }
        // three walls with narrow and wide gaps at different heights
        "gates" | "oneway" => {
            for (x, gaps) in [
                (296, [(48, 80), (256, 280), (440, 504)]),
                (472, [(128, 152), (232, 304), (384, 408)]),
                (648, [(32, 56), (168, 232), (464, 496)]),
            ] {
                let mut top = 0;
                for (from, to) in gaps {
                    s.walls.push([x, top, x + 16, from]);
                    top = to;
                }
                s.walls.push([x, top, x + 16, 540]);
            }
            if name == "oneway" {
                s.teams = vec![((88, 120), (872, 420)), ((88, 420), (872, 120))];
                s.units_per_team = 500;
            }
        }
        // the map of the game at half size
        "cross" => {
            s.walls = vec![
                [472, 136, 488, 404],
                [200, 264, 380, 276],
                [580, 264, 760, 276],
            ];
            s.teams = corners(960, 540, (120, 120));
            s.units_per_team = 625;
        }
        // the map of the game as main.rs builds it, slow to run
        "main" => {
            s.size = (1920, 1080);
            s.walls = vec![
                [944, 272, 976, 808],
                [400, 528, 760, 552],
                [1160, 528, 1520, 552],
            ];
            s.teams = corners(1920, 1080, (240, 240));
            s.units_per_team = 2500;
            s.tick_limit = 5000;
        }
        _ => panic!("unknown scenario {name}"),
    }
    s
}

#[derive(Clone, Copy)]
struct Result {
    mean: f64,
    t50: usize,
    t90: usize,
    end: usize,
    done: usize,
}

fn run(name: &str, seed: i32, crowd: CrowdParams) -> Result {
    let sc = scenario(name);
    let mut game = Game::new(SimVec2::from_ints(sc.size.0, sc.size.1));
    game.crowd = crowd;
    for [a, b, c, d] in &sc.walls {
        game.map.fill_rect(
            SimVec2::from_ints(*a, *b),
            SimVec2::from_ints(*c, *d),
            Tile::Wall,
        );
    }

    // the seed shifts the spawn blocks a little, so one lucky layout cannot win
    let jitter = SimVec2::from_ints((seed * 13) % 17 - 8, (seed * 7) % 13 - 6);
    let count = sc.units_per_team;
    let width = count.isqrt();
    let arrival = SimScalar::strict_from_num(count.isqrt() * 3);
    let mut units = Vec::new();

    for &(center, goal) in &sc.teams {
        let team = game.spawn_team();
        let center = SimVec2::from_ints(center.0, center.1) + jitter;
        let half = SimVec2::from_ints(width - 1, count / width - 1) * s!(2);
        let goal = SimVec2::from_ints(goal.0, goal.1);
        for i in 0..count {
            let pos = center + SimVec2::from_ints(i % width, i / width) * s!(4) - half;
            let unit = game.spawn_unit(pos, TeamMember(team));
            // movement only: nobody dies mid-benchmark
            game.entities
                .remove_one::<Weapons>(unit)
                .expect("unit weapons");
            units.push((unit, goal));
        }
        game.queue_next_command(Command::SetTeamTask {
            team,
            destination: goal,
        })
        .expect("queue team task");
    }

    let total = units.len();
    let percent: usize = env::var("DONE").map_or(DONE_PERCENT, |v| v.parse().expect("percent"));
    let mut arrived = vec![false; total];
    let (mut done, mut sum, mut t50, mut t90) = (0, 0, sc.tick_limit, sc.tick_limit);

    let mut end = sc.tick_limit;

    for tick in 1..=sc.tick_limit {
        game.update();

        for (arrived, &(unit, goal)) in arrived.iter_mut().zip(&units) {
            if *arrived {
                continue;
            }
            let pos = game.entities.query_one_mut::<&Position>(unit).unwrap().0;
            if pos.distance_squared(goal) <= arrival * arrival {
                *arrived = true;
                done += 1;
                sum += tick;
            }
        }

        if done * 2 >= total {
            t50 = t50.min(tick);
        }
        if done * 10 >= total * 9 {
            t90 = t90.min(tick);
        }
        if done * 100 >= total * percent {
            end = tick;
            break;
        }
    }

    // units still on the way count as arriving at the limit
    sum += (total - done) * sc.tick_limit;

    Result {
        mean: sum as f64 / total as f64,
        t50,
        t90,
        end,
        done: done * 100 / total,
    }
}

fn parse(config: &str) -> CrowdParams {
    let mut p = CrowdParams::default();
    for pair in config
        .split(',')
        .filter(|p| !p.is_empty() && *p != "default")
    {
        let (key, value) = pair.split_once('=').expect("expected key=value");
        let number = || value.parse::<u32>().expect("whole number");
        let fixed = || value.parse::<SimScalar>().expect("number");
        match key {
            "directional" => p.directional = number() != 0,
            "occupancy" => p.occupancy = fixed(),
            "slow" => p.slow = fixed(),
            "opposing" => p.opposing = fixed(),
            "gamma" => p.gamma = number(),
            "cost" => p.cost = number(),
            "max" => p.max_cost = number(),
            _ => panic!("unknown key {key}"),
        }
    }
    p
}

/// Runs every job on its own single threaded pool, one worker per core
fn run_all(jobs: &[(CrowdParams, &str, i32)]) -> Vec<Result> {
    let next = AtomicUsize::new(0);
    let results = Mutex::new(vec![None; jobs.len()]);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get());

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let pool = rayon::ThreadPoolBuilder::new()
                    .num_threads(1)
                    .build()
                    .expect("Rayon pool");
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&(crowd, name, seed)) = jobs.get(i) else {
                        break;
                    };
                    let result = pool.install(|| run(name, seed, crowd));
                    results.lock().unwrap()[i] = Some(result);
                }
            });
        }
    });

    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.expect("job finished"))
        .collect()
}

fn main() {
    let list = |key: &str, default: &str| env::var(key).unwrap_or_else(|_| default.into());
    let scenarios = list("SCENARIOS", DEFAULT_SCENARIOS);
    let seeds = list("SEEDS", "0,1");
    let cases: Vec<(&str, i32)> = scenarios
        .split(',')
        .flat_map(|name| {
            seeds
                .split(',')
                .map(move |seed| (name, seed.parse().expect("seed")))
        })
        .collect();

    let mut configs: Vec<String> = env::args().skip(1).collect();
    if configs.is_empty() {
        configs = vec!["directional=0".into(), "default".into()];
    }
    if env::var_os("NOBASE").is_none() {
        configs.insert(0, "cost=0".into());
    }

    let jobs: Vec<_> = configs
        .iter()
        .flat_map(|c| {
            let crowd = parse(c);
            cases.iter().map(move |&(name, seed)| (crowd, name, seed))
        })
        .collect();
    let results = run_all(&jobs);
    let baseline = &results[..cases.len()];

    println!("config|scenario|seed|mean|t50|t90|end|arrived%");
    for (config, chunk) in configs.iter().zip(results.chunks(cases.len())) {
        for ((name, seed), r) in cases.iter().zip(chunk) {
            println!(
                "{config}|{name}|{seed}|{:.0}|{}|{}|{}|{}",
                r.mean, r.t50, r.t90, r.end, r.done
            );
        }
    }
    println!("\nscore (below 1 beats no avoidance)|config");
    for (config, chunk) in configs.iter().zip(results.chunks(cases.len())) {
        let log: f64 = chunk
            .iter()
            .zip(baseline)
            .map(|(r, b)| (r.mean / b.mean).ln())
            .sum();
        println!("{:.4}|{config}", (log / cases.len() as f64).exp());
    }
}
