// Copy to src/bin/benchmark.rs in perczakium-rts-trials.
// cargo run --release --bin benchmark -- 100000 8 300 scaled
// Args: units, Rayon threads, measured ticks, scaled|fixed, wall edit interval, paced|unpaced
// A wall edit interval of N paints or erases one tile every N ticks, 0 never does.
// paced sleeps out the rest of each 50 ms tick, as the game does between updates.
use perczakium_rts_trials::{
    game::{Game, TeamMember},
    map::{TILE_SIZE, Tile},
};
use perczakium_rts_trials::{
    s,
    sim_math::{SimScalar, SimVec2, sqrt},
    update_manager::TICK_TIME,
};
use std::{env, fs, time::Instant};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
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
    const WARMUP: usize = 20;
    let mut samples = Vec::with_capacity(ticks);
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
            samples.push(start.elapsed().as_secs_f64() * 1000.0);
        }

        if pacing == "paced" {
            std::thread::sleep(dt.saturating_sub(start.elapsed()));
        }
    }

    samples.sort_by(f64::total_cmp);
    let mean = samples.iter().sum::<f64>() / ticks as f64;
    let median = if ticks % 2 == 0 {
        (samples[ticks / 2 - 1] + samples[ticks / 2]) * 0.5
    } else {
        samples[ticks / 2]
    };
    let p99 = samples[((ticks as f64 * 0.99).ceil() as usize).saturating_sub(1)];
    println!("units,threads,mode,ticks,mean_ms,median_ms,p99_ms,max_ms,theoretical_tps");
    println!(
        "{units},{threads},{mode},{ticks},{mean:.3},{median:.3},{p99:.3},{:.3},{:.2}",
        samples[ticks - 1],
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

    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            eprintln!("Peak RSS: {}", line.trim_start_matches("VmHWM:").trim());
        }
    }
}
