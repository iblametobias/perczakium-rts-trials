// Copy to src/bin/benchmark.rs in perczakium-rts-trials.
// cargo run --release --bin benchmark -- 100000 8 300 scaled
// Args: units, Rayon threads, measured ticks, scaled|fixed, wall edit interval, paced|unpaced
// A wall edit interval of N paints or erases one tile every N ticks, 0 never does.
// paced sleeps out the rest of each 50 ms tick, as the game does between updates.
use std::{env, fs, time::{Duration, Instant}};
use macroquad::{color::colors, math::Vec2};
use perczakium_rts_trials::{game::{Game, TeamMember}, map::{TILE_SIZE, Tile}};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let units: usize = args.first().map_or(Ok(100_000), |s| s.parse()).expect("units");
    let threads: usize = args.get(1).map_or(Ok(std::thread::available_parallelism().map_or(1, |n| n.get())), |s| s.parse()).expect("threads");
    let ticks: usize = args.get(2).map_or(Ok(300), |s| s.parse()).expect("ticks");
    let mode = args.get(3).map_or("scaled", String::as_str);
    assert!(units >= 4 && ticks > 0 && threads > 0);
    assert!(matches!(mode, "fixed" | "scaled"));
    let edit_every: usize = args.get(4).map_or(Ok(0), |s| s.parse()).expect("wall edit interval");
    let pacing = args.get(5).map_or("unpaced", String::as_str);
    assert!(matches!(pacing, "paced" | "unpaced"));

    rayon::ThreadPoolBuilder::new().num_threads(threads).build_global().expect("Rayon pool");

    let scale = if mode == "scaled" { (units as f32 / 10_000.0).sqrt() } else { 1.0 };
    let map = Vec2::new(1920.0, 1080.0) * scale;
    let mut game = Game::new(map);
    let fractions = [
        Vec2::new(0.25, 0.25), Vec2::new(0.75, 0.75),
        Vec2::new(0.25, 0.75), Vec2::new(0.75, 0.25),
    ];
    let colors = [colors::RED, colors::BLUE, colors::PURPLE, colors::WHITE];
    let spacing = 4.0_f32;

    for team in 0..4 {
        let entity = game.spawn_team(colors[team]);
        let n = units / 4 + usize::from(team < units % 4);
        let width = ((n as f32 * map.x / map.y).sqrt().ceil() as usize).max(1);
        let height = n.div_ceil(width);
        let extent = Vec2::new((width - 1) as f32, (height - 1) as f32) * spacing;
        assert!(extent.x + spacing <= map.x * 0.5 && extent.y + spacing <= map.y * 0.5,
            "Requested units do not fit without overlap; use scaled mode");
        let center = fractions[team] * map;
        for i in 0..n {
            let offset = Vec2::new((i % width) as f32, (i / width) as f32) * spacing - extent * 0.5;
            game.spawn_unit(center + offset, TeamMember(entity));
        }
        // Opposing teams exchange destinations.
        game.set_task(fractions[team ^ 1] * map, entity);
    }

    let dt = Duration::from_millis(50);
    const WARMUP: usize = 20;
    let mut samples = Vec::with_capacity(ticks);
    let mut edits = 0;
    for tick in 0..WARMUP + ticks {
        let start = Instant::now();

        // a 100 tile stroke down the middle, painted and then erased
        if edit_every != 0 && tick >= WARMUP && tick % edit_every == 0 {
            let tile = if edits / 100 % 2 == 0 { Tile::Wall } else { Tile::Open };
            let offset = Vec2::new(0.0, (edits % 100) as f32 * TILE_SIZE);
            game.set_tile(map * Vec2::new(0.5, 0.15) + offset, tile);
            edits += 1;
        }

        game.update(dt);
        if tick >= WARMUP { samples.push(start.elapsed().as_secs_f64() * 1000.0); }

        if pacing == "paced" { std::thread::sleep(dt.saturating_sub(start.elapsed())); }
    }

    samples.sort_by(f64::total_cmp);
    let mean = samples.iter().sum::<f64>() / ticks as f64;
    let median = if ticks % 2 == 0 { (samples[ticks / 2 - 1] + samples[ticks / 2]) * 0.5 }
        else { samples[ticks / 2] };
    let p99 = samples[((ticks as f64 * 0.99).ceil() as usize).saturating_sub(1)];
    println!("units,threads,mode,ticks,mean_ms,median_ms,p99_ms,max_ms,theoretical_tps");
    println!("{units},{threads},{mode},{ticks},{mean:.3},{median:.3},{p99:.3},{:.3},{:.2}",
        samples[ticks - 1], 1000.0 / mean);
    eprintln!("Map: {:.0} x {:.0}; simulation dt=50ms; warmup: {WARMUP} ticks", map.x, map.y);
    eprintln!("Phase stats (per invocation, INCLUDING warmup; grid x3, collisions x2 per tick):");
    let mut phases: Vec<_> = game.take_profilers().into_iter().collect();
    phases.sort_by_key(|(name, _)| *name);
    for (name, profiler) in phases { eprintln!("{name}: {}", profiler.get_stats()); }
    let (batches, waits) = game.flow_batch_stats();
    eprintln!("Flow batches (including warmup): {batches}, main thread waited for {waits}");

    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|line| line.starts_with("VmHWM:")) {
            eprintln!("Peak RSS: {}", line.trim_start_matches("VmHWM:").trim());
        }
    }
}
