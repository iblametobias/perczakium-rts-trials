// cargo run --release --bin benchmark -- suite [threads]
// Appends a table for 100 to 40000 units to BENCHMARK.md.
// cargo run --release --bin benchmark -- 100000 8 300 scaled
// Args: units, Rayon threads, measured ticks, scaled|fixed, wall edit interval, paced|unpaced
// A wall edit interval of N paints or erases one tile every N ticks, 0 never does.
// paced sleeps out the rest of each 50 ms tick, as the game does between updates.
use perczakium_rts_trials::{
    game::{Game, TeamMember},
    map::{TILE_SIZE, Tile},
};
use perczakium_rts_trials::{
    profiler::{PerformanceStats, Profiler},
    s,
    sim_math::{SimScalar, SimVec2, sqrt},
    update_manager::TICK_TIME,
};
use std::{
    env::{
        self,
        consts::{ARCH, OS},
    },
    fs,
    io::Write,
    process::Command,
    time::{Duration, Instant},
};

const WARMUP: usize = 20;
const SUITE_UNITS: [usize; 5] = [100, 400, 1600, 10_000, 40_000];
const SUITE_TICKS: usize = 300;

struct Run {
    game: Game,
    map: SimVec2,
    /// Tick times after warmup
    stats: PerformanceStats,
    /// State hash of every tick, only when asked for
    hashes: Vec<u64>,
}

fn simulate(
    units: usize,
    ticks: usize,
    mode: &str,
    edit_every: usize,
    paced: bool,
    hash: bool,
) -> Run {
    let scale = if mode == "scaled" {
        sqrt(SimScalar::strict_from_num(units) / s!(10000))
    } else {
        s!(1)
    };
    let map = SimVec2::from_ints(1920, 1080) * scale;
    let mut game = Game::new(map);
    let fractions = [
        SimVec2::new(s!(0.25), s!(0.25)),
        SimVec2::new(s!(0.75), s!(0.75)),
        SimVec2::new(s!(0.25), s!(0.75)),
        SimVec2::new(s!(0.75), s!(0.25)),
    ];
    let spacing = s!(4);
    for team in 0..4 {
        let entity = game.spawn_team();
        let n = units / 4 + usize::from(team < units % 4);
        let width = sqrt(SimScalar::strict_from_num(n).strict_mul(map.x.strict_div(map.y)))
            .ceil()
            .to_num::<usize>()
            .max(1);
        let height = n.div_ceil(width);
        let extent = SimVec2::new(
            SimScalar::strict_from_num(width - 1),
            SimScalar::strict_from_num(height - 1),
        ) * spacing;
        assert!(
            extent.x + spacing <= map.x * s!(0.5) && extent.y + spacing <= map.y * s!(0.5),
            "Requested units do not fit without overlap; use scaled mode"
        );
        let center = fractions[team].component_mul(map);
        for i in 0..n {
            let offset = SimVec2::new(
                SimScalar::strict_from_num(i % width),
                SimScalar::strict_from_num(i / width),
            ) * spacing
                - extent * s!(0.5);
            game.spawn_unit(center + offset, TeamMember(entity));
        }
        game.set_task(fractions[team ^ 1].component_mul(map), entity);
    }
    let dt = TICK_TIME;
    let mut profiler = Profiler::new();
    let mut hashes = Vec::new();
    let mut edits = 0;
    for tick in 0..WARMUP + ticks {
        let start = Instant::now();

        // a 100 tile stroke down the middle, painted and then erased
        if edit_every != 0 && tick >= WARMUP && tick % edit_every == 0 {
            let tile = if edits / 100 % 2 == 0 {
                Tile::Wall
            } else {
                Tile::Open
            };
            let offset = SimVec2::new(s!(0), SimScalar::strict_from_num(edits % 100) * TILE_SIZE);
            game.set_tile(
                map.component_mul(SimVec2::new(s!(0.5), s!(0.15))) + offset,
                tile,
            );
            edits += 1;
        }

        game.update();
        if tick >= WARMUP {
            profiler.record_tick(start.elapsed());
        }

        if hash {
            hashes.push(game.state_hash());
        }

        if paced {
            std::thread::sleep(dt.saturating_sub(start.elapsed()));
        }
    }

    Run {
        game,
        map,
        stats: profiler.get_stats(),
        hashes,
    }
}

/// Runs the whole table and appends it to BENCHMARK.md.
/// Each size runs twice, on `threads` and on 1 thread, and every tick has to match.
fn suite(threads: usize) {
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .expect("Rayon pool")
    };
    let (many, one) = (pool(threads), pool(1));

    let commit = Command::new("git")
        .args(["describe", "--always", "--dirty"])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .unwrap_or_default();
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };

    let mut table = format!(
        "\n## {ARCH}-{OS}, {threads} threads, {profile}, commit {}\n\n\
         {SUITE_TICKS} ticks after {WARMUP} warmup, scaled map, budget 50 ms per tick.\n\n\
         |units|avg|med|p99|max|determinism|\n|-|-|-|-|-|-|\n",
        commit.trim()
    );
    for units in SUITE_UNITS {
        eprintln!("{units} units...");
        let run = |pool: &rayon::ThreadPool| {
            pool.install(|| simulate(units, SUITE_TICKS, "scaled", 0, false, true))
        };
        let (main, single) = (run(&many), run(&one));
        let verdict = if main.hashes == single.hashes {
            "ok"
        } else {
            "DIVERGED"
        };
        let row = format!(
            "|{units}|{:.2?}|{:.2?}|{:.2?}|{:.2?}|{verdict} `{:016x}`|\n",
            main.stats.avg,
            main.stats.med,
            main.stats.p99,
            main.stats.max,
            main.hashes.last().expect("ticks"),
        );
        eprint!("{row}");
        table.push_str(&row);
    }

    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("BENCHMARK.md")
        .and_then(|mut file| file.write_all(table.as_bytes()))
        .expect("write BENCHMARK.md");
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "suite") {
        let threads = args
            .get(1)
            .map_or(
                Ok(std::thread::available_parallelism().map_or(1, |n| n.get())),
                |s| s.parse(),
            )
            .expect("threads");
        suite(threads);
        return;
    }
    let units: usize = args
        .first()
        .map_or(Ok(100_000), |s| s.parse())
        .expect("units");
    let threads: usize = args
        .get(1)
        .map_or(
            Ok(std::thread::available_parallelism().map_or(1, |n| n.get())),
            |s| s.parse(),
        )
        .expect("threads");
    let ticks: usize = args.get(2).map_or(Ok(300), |s| s.parse()).expect("ticks");
    let mode = args.get(3).map_or("scaled", String::as_str);
    assert!(units >= 4 && ticks > 0 && threads > 0);
    assert!(matches!(mode, "fixed" | "scaled"));
    let edit_every: usize = args
        .get(4)
        .map_or(Ok(0), |s| s.parse())
        .expect("wall edit interval");
    let pacing = args.get(5).map_or("unpaced", String::as_str);
    assert!(matches!(pacing, "paced" | "unpaced"));

    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build_global()
        .expect("Rayon pool");

    let mut run = simulate(units, ticks, mode, edit_every, pacing == "paced", false);
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    let stats = &run.stats;
    let (mean, median) = (ms(stats.avg), ms(stats.med));
    let (p99, max) = (ms(stats.p99), ms(stats.max));
    let (map, game) = (run.map, &mut run.game);
    println!("units,threads,mode,ticks,mean_ms,median_ms,p99_ms,max_ms,theoretical_tps");
    println!(
        "{units},{threads},{mode},{ticks},{mean:.3},{median:.3},{p99:.3},{:.3},{:.2}",
        max,
        1000.0 / mean
    );
    eprintln!(
        "Map: {:.0} x {:.0}; simulation dt=50ms; warmup: {WARMUP} ticks",
        map.x, map.y
    );
    eprintln!("Phase stats (per invocation, INCLUDING warmup; grid x3, collisions x2 per tick):");
    let mut phases: Vec<_> = game.take_profilers().into_iter().collect();
    phases.sort_by_key(|(name, _)| *name);
    for (name, profiler) in phases {
        eprintln!("{name}: {}", profiler.get_stats());
    }
    let (batches, waits) = game.flow_batch_stats();
    eprintln!("Flow batches (including warmup): {batches}, main thread waited for {waits}");
    eprintln!("Economic flows: {:?}", game.economic_flow_stats());

    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            eprintln!("Peak RSS: {}", line.trim_start_matches("VmHWM:").trim());
        }
    }
}
