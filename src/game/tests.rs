use crate::{s, sim_math::*};
use std::{
    env::consts::{ARCH, OS},
    fs,
    hash::Hasher,
    path::Path,
    sync::mpsc,
    time::Duration,
};

use crate::map::{TILE_SIZE, Tile};

use super::{
    APPLY_DELAY, Command, Game, Mass, Position, Tasks, TeamMember, Velocity,
    flow::{FlowBatch, MAX_BATCH},
    physics::AVOID_MARGIN,
    units::{Post, PostPhase},
};

fn one_unit(map_size: SimVec2, start: SimVec2) -> (Game, hecs::Entity, hecs::Entity) {
    let mut game = Game::new(map_size);
    let team = game.spawn_team();
    let unit = game.spawn_unit(start, TeamMember(team));
    (game, team, unit)
}

fn step(game: &mut Game, unit: hecs::Entity) -> SimVec2 {
    game.update();
    game.entities.get::<&Position>(unit).unwrap().0
}

#[test]
fn field_is_held_until_its_tick() {
    let start = vec2(s!(160.0), s!(160.0));
    let (mut game, team, unit) = one_unit(vec2(s!(320.0), s!(320.0)), start);
    game.set_task(vec2(s!(300.0), s!(160.0)), team);

    game.update();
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
    let start = vec2(s!(160.0), s!(160.0));
    let (mut game, team, unit) = one_unit(vec2(s!(320.0), s!(320.0)), start);
    game.set_task(vec2(s!(300.0), s!(160.0)), team);
    game.update();

    // hand the real result over long after its tick is reached
    let real = game.navigation.batch.take().unwrap();
    let (sender, fields) = mpsc::channel();
    std::thread::spawn(move || {
        let built = real.fields.recv().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        sender.send(built).unwrap();
    });
    game.navigation.batch = Some(FlowBatch {
        apply_tick: real.apply_tick,
        input_hash: real.input_hash,
        fields,
    });

    for _ in 1..APPLY_DELAY {
        assert_eq!(step(&mut game, unit), start);
    }
    assert!(step(&mut game, unit).x > start.x);
    assert_eq!(game.flow_batch_stats(), (1, 1));
}

#[test]
fn unfinished_field_can_be_waited_out() {
    let start = vec2(s!(160.0), s!(160.0));
    let (mut game, team, unit) = one_unit(vec2(s!(320.0), s!(320.0)), start);
    game.set_task(vec2(s!(300.0), s!(160.0)), team);
    game.update();

    // hold the result back until the test releases it
    let real = game.navigation.batch.take().unwrap();
    let built = real.fields.recv().unwrap();
    let (sender, fields) = mpsc::channel();
    game.navigation.batch = Some(FlowBatch {
        apply_tick: real.apply_tick,
        input_hash: real.input_hash,
        fields,
    });

    for _ in 1..APPLY_DELAY {
        assert!(game.can_update());
        game.update();
    }
    assert!(!game.can_update());
    sender.send(built).unwrap();
    // asking twice must not lose the result
    assert!(game.can_update());
    assert!(game.can_update());
    assert!(step(&mut game, unit).x > start.x);
    assert_eq!(game.flow_batch_stats(), (1, 0));
}

#[test]
fn cancelled_order_never_applies() {
    let start = vec2(s!(160.0), s!(160.0));
    let (mut game, team, unit) = one_unit(vec2(s!(320.0), s!(320.0)), start);
    game.set_task(vec2(s!(300.0), s!(160.0)), team);
    game.update();
    game.unset_task(team);

    for _ in 0..APPLY_DELAY * 4 {
        assert_eq!(step(&mut game, unit), start);
    }
}

#[test]
fn replaced_order_never_applies() {
    let start = vec2(s!(160.0), s!(160.0));
    for cancel_first in [false, true] {
        let (mut game, team, unit) = one_unit(vec2(s!(320.0), s!(320.0)), start);
        game.set_task(vec2(s!(300.0), s!(160.0)), team);
        game.update();
        if cancel_first {
            game.unset_task(team);
        }
        game.set_task(vec2(s!(20.0), s!(160.0)), team);

        // the second batch leaves when the stale one is due
        for _ in 1..2 * APPLY_DELAY {
            assert_eq!(step(&mut game, unit), start);
        }
        // A reversed order needs time to turn before it drives forward.
        for _ in 0..12 {
            assert!(step(&mut game, unit).x <= start.x);
        }
        assert!(position(&game, unit).x < start.x);
    }
}

fn position(game: &Game, unit: hecs::Entity) -> SimVec2 {
    game.entities.get::<&Position>(unit).unwrap().0
}

fn queued(game: &Game, unit: hecs::Entity) -> usize {
    game.entities.get::<&Tasks>(unit).unwrap().queue.len()
}

fn block(game: &mut Game, team: hecs::Entity, corner: SimVec2, count: usize) -> Vec<hecs::Entity> {
    let side = count.isqrt() + usize::from(count.isqrt() * count.isqrt() < count);
    (0..count)
        .map(|i| {
            game.spawn_unit(
                corner
                    + vec2(
                        SimScalar::strict_from_num(i % side),
                        SimScalar::strict_from_num(i / side),
                    ) * s!(4.0),
                TeamMember(team),
            )
        })
        .collect()
}

#[test]
fn only_ordered_units_move() {
    let start = vec2(s!(40.0), s!(40.0));
    let (mut game, team, unit) = one_unit(vec2(s!(320.0), s!(320.0)), start);
    let idle = game.spawn_unit(vec2(s!(40.0), s!(280.0)), TeamMember(team));
    game.order([unit], vec2(s!(200.0), s!(40.0)), false);

    for _ in 0..40 {
        game.update();
    }

    assert!(position(&game, unit).x > start.x);
    assert_eq!(position(&game, idle), vec2(s!(40.0), s!(280.0)));
}

#[test]
fn queued_waypoints_are_visited_in_order_without_stopping() {
    let (first, second) = (vec2(s!(200.0), s!(40.0)), vec2(s!(200.0), s!(200.0)));
    let (mut game, _, unit) = one_unit(vec2(s!(320.0), s!(320.0)), vec2(s!(40.0), s!(40.0)));
    game.order([unit], first, false);
    game.order([unit], second, true);

    let mut switched = false;
    for tick in 0..600 {
        game.update();
        if !switched && queued(&game, unit) == 1 {
            switched = true;
            assert!(position(&game, unit).distance(first) <= TILE_SIZE + s!(1.0));
        }
        if (60..220).contains(&tick) {
            let speed = game.entities.get::<&Velocity>(unit).unwrap().0.length();
            assert!(speed > s!(10.0), "slowed to {speed} on tick {tick}");
        }
    }

    assert!(switched);
    assert!(position(&game, unit).distance(second) < TILE_SIZE);
}

#[test]
fn a_new_order_replaces_the_queue_and_clearing_stops() {
    let (mut game, _, unit) = one_unit(vec2(s!(320.0), s!(320.0)), vec2(s!(160.0), s!(160.0)));
    game.order([unit], vec2(s!(300.0), s!(160.0)), false);
    game.order([unit], vec2(s!(300.0), s!(300.0)), true);
    game.order([unit], vec2(s!(20.0), s!(160.0)), false);
    assert_eq!(queued(&game, unit), 1);

    game.order([unit], vec2(s!(20.0), s!(20.0)), true);
    for _ in 0..40 {
        game.update();
    }
    game.clear_orders([unit]);
    assert_eq!(queued(&game, unit), 0);

    // momentum runs out, then nothing moves it
    for _ in 0..200 {
        game.update();
    }
    let rest = position(&game, unit);
    for _ in 0..40 {
        game.update();
    }
    assert!(position(&game, unit).distance(rest) < s!(0.01));
    assert!(game.navigation.orders.is_empty() && game.navigation.flows.is_empty());
}

#[test]
fn a_whole_group_moves_on_from_a_waypoint() {
    let mut game = Game::new(vec2(s!(640.0), s!(360.0)));
    let team = game.spawn_team();
    let units = block(&mut game, team, vec2(s!(40.0), s!(40.0)), 400);
    game.order(units.iter().copied(), vec2(s!(320.0), s!(80.0)), false);
    game.order(units.iter().copied(), vec2(s!(560.0), s!(280.0)), true);

    for _ in 0..1500 {
        game.update();
    }

    let stuck = units
        .iter()
        .filter(|&&unit| queued(&game, unit) > 1)
        .count();
    assert_eq!(stuck, 0);
}

#[test]
fn many_orders_are_built_over_several_batches() {
    let mut game = Game::new(vec2(s!(320.0), s!(320.0)));
    let team = game.spawn_team();
    let units = block(&mut game, team, vec2(s!(40.0), s!(40.0)), MAX_BATCH * 2 + 1);
    for (i, &unit) in units.iter().enumerate() {
        game.order(
            [unit],
            vec2(
                s!(280.0),
                s!(20.0) + s!(14.0) * SimScalar::strict_from_num(i),
            ),
            false,
        );
    }

    for _ in 0..APPLY_DELAY * 3 + 1 {
        game.update();
    }

    assert_eq!(game.navigation.flows.len(), units.len());
}

/// Orders, cancellations and wall edits while batches are in flight
fn scripted_run() -> Vec<u64> {
    let mut game = Game::new(vec2(s!(640.0), s!(360.0)));
    game.map.fill_rect(
        vec2(s!(312.0), s!(80.0)),
        vec2(s!(328.0), s!(280.0)),
        Tile::Wall,
    );

    let corners = [
        vec2(s!(80.0), s!(80.0)),
        vec2(s!(560.0), s!(280.0)),
        vec2(s!(80.0), s!(280.0)),
        vec2(s!(560.0), s!(80.0)),
    ];
    let teams = corners.map(|corner| {
        let team = game.spawn_team();
        for i in 0..100 {
            let offset = vec2(
                SimScalar::strict_from_num(i % 10),
                SimScalar::strict_from_num(i / 10),
            ) * s!(4.0);
            game.spawn_unit(corner + offset, TeamMember(team));
        }
        team
    });
    for i in 0..4 {
        game.queue_next_command(Command::SetTeamTask {
            team: teams[i],
            destination: corners[i ^ 1],
        })
        .unwrap();
    }

    let mut hashes = Vec::new();
    for tick in 0..300 {
        if tick % 7 == 0 {
            let x = s!(100.0) + SimScalar::strict_from_num(tick / 7 % 40) * s!(8.0);
            game.queue_next_command(Command::SetTile {
                position: vec2(x, s!(180.0)),
                tile: Tile::Wall,
            })
            .unwrap();
        }
        if tick == 41 {
            game.queue_next_command(Command::SetTeamTask {
                team: teams[0],
                destination: corners[2],
            })
            .unwrap();
        }
        if tick == 42 {
            game.queue_next_command(Command::ClearTeamTask { team: teams[1] })
                .unwrap();
        }
        if tick == 90 {
            game.queue_next_command(Command::SetTeamTask {
                team: teams[1],
                destination: corners[0],
            })
            .unwrap();
        }
        if tick == 100 {
            let mut units = game.team_units(teams[2]);
            units.sort_unstable();
            let half: Vec<_> = units.into_iter().step_by(2).collect();
            game.queue_next_command(Command::Order {
                units: half.clone(),
                destination: corners[3],
                append: false,
            })
            .unwrap();
            game.queue_next_command(Command::Order {
                units: half,
                destination: corners[0],
                append: true,
            })
            .unwrap();
        }
        game.update();
        hashes.push(game.state_hash());
    }
    hashes
}

#[test]
fn identical_runs_are_bit_identical() {
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(scripted_run)
    };
    let single = run(1);
    let multiple = run(4);
    for (tick, (a, b)) in single.iter().zip(&multiple).enumerate() {
        assert_eq!(a, b, "state hash diverged at tick {}", tick + 1);
    }
    assert_eq!(single, run(4));
}

fn replay_digest(hashes: &[u64]) -> u64 {
    let mut digest = super::determinism::StateHasher::default();
    for &hash in hashes {
        digest.write_u64(hash);
    }
    digest.finish()
}

/// Gameplay 5 deliberately changes the state hash and simulation. The old
/// golden digest (0x1348_5026_fab9_7b23) is obsolete. Pin the new digest after
/// verifying it on multiple architectures; an explicit expected digest still
/// enforces an exact cross-platform comparison.
const REPLAY_DIGEST: Option<u64> = None;

/// Every architecture, OS and build profile has to reproduce the same replay.
/// The per-tick hashes are written out so two machines can be diffed.
#[test]
fn replay_matches_across_architectures() {
    let hashes = scripted_run();
    let digest = replay_digest(&hashes);

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/determinism");
    fs::create_dir_all(&dir).unwrap();
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let path = dir.join(format!("{ARCH}-{OS}-{profile}.txt"));
    let lines: String = hashes
        .iter()
        .enumerate()
        .map(|(tick, hash)| format!("{} {hash:016x}\n", tick + 1))
        .collect();
    fs::write(&path, lines).unwrap();

    eprintln!("{ARCH}-{OS} {profile} replay digest: {digest:016x}");
    eprintln!("per-tick hashes: {}", path.display());
    let expected = std::env::var("PERCZAKIUM_REPLAY_DIGEST")
        .ok()
        .map(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).expect("hex replay digest"))
        .or(REPLAY_DIGEST);
    if let Some(expected) = expected {
        assert_eq!(
            digest, expected,
            "replay differs from the recorded one: got {digest:#018x}"
        );
    } else {
        eprintln!(
            "No approved gameplay-5 golden digest yet; compare the exported hashes on a second machine."
        );
        assert_eq!(hashes, scripted_run(), "local replay differs");
    }
}

#[test]
fn commands_are_applied_only_at_their_tick_in_submission_order() {
    let (mut game, _, unit) = one_unit(vec2(s!(320.0), s!(320.0)), vec2(s!(40.0), s!(40.0)));
    let order = Command::Order {
        units: vec![unit, unit],
        destination: vec2(s!(200.0), s!(40.0)),
        append: false,
    };
    let err = game.queue_command(0, order.clone()).unwrap_err();
    assert_eq!(err.current_tick, 0);
    assert_eq!(err.command_tick, 0);
    game.queue_command(2, order.clone()).unwrap();
    game.queue_command(2, Command::ClearOrders { units: vec![unit] })
        .unwrap();
    game.queue_command(3, order).unwrap();

    game.update();
    assert_eq!(game.current_tick(), 1);
    assert_eq!(queued(&game, unit), 0);
    game.update();
    assert_eq!(queued(&game, unit), 0);
    assert!(game.navigation.orders.is_empty());
    assert!(
        game.queue_command(2, Command::ClearOrders { units: vec![unit] })
            .is_err()
    );

    game.update();
    assert_eq!(queued(&game, unit), 1);
}

#[test]
fn state_hash_canonicalizes_command_recipients() {
    let (mut first, team, a) = one_unit(vec2(s!(320.0), s!(320.0)), vec2(s!(40.0), s!(40.0)));
    let b = first.spawn_unit(vec2(s!(48.0), s!(40.0)), TeamMember(team));
    let (mut second, team, c) = one_unit(vec2(s!(320.0), s!(320.0)), vec2(s!(40.0), s!(40.0)));
    let d = second.spawn_unit(vec2(s!(48.0), s!(40.0)), TeamMember(team));
    assert_eq!(first.state_hash(), second.state_hash());
    first
        .queue_next_command(Command::ClearOrders {
            units: vec![b, a, b],
        })
        .unwrap();
    assert_ne!(first.state_hash(), second.state_hash());
    second
        .queue_next_command(Command::ClearOrders { units: vec![c, d] })
        .unwrap();
    assert_eq!(first.state_hash(), second.state_hash());
}

#[test]
fn state_hash_tracks_simulation_ticks() {
    let mut game = Game::new(vec2(s!(320.0), s!(320.0)));
    let before = game.state_hash();
    game.update();
    assert_ne!(before, game.state_hash());
}

#[test]
fn collision_separates_overlapping_units() {
    let (mut game, team, a) = one_unit(SimVec2::from_ints(320, 320), SimVec2::from_ints(80, 80));
    let b = game.spawn_unit(SimVec2::from_ints(81, 80), TeamMember(team));
    game.update();
    let distance = position(&game, a).distance(position(&game, b));
    assert!(
        distance >= s!(3.19) && distance <= s!(3.21),
        "distance {distance}"
    );
}

#[test]
fn wall_collision_preserves_tangential_velocity() {
    let (mut game, _, unit) = one_unit(SimVec2::from_ints(320, 320), vec2(s!(79), s!(40)));
    game.map.fill_rect(
        SimVec2::from_ints(80, 0),
        SimVec2::from_ints(88, 320),
        Tile::Wall,
    );
    game.entities.get::<&mut Velocity>(unit).unwrap().0 = SimVec2::from_ints(5, 3);
    game.clamp_to_map();
    let p = position(&game, unit);
    let v = game.entities.get::<&Velocity>(unit).unwrap().0;
    assert!((p.x - s!(78.4)).abs() <= SimScalar::from_bits(2));
    assert_eq!(p.y, s!(40));
    assert_eq!(v, SimVec2::from_ints(0, 3));
}

fn post(game: &Game, unit: hecs::Entity) -> Option<Post> {
    game.entities.get::<&Tasks>(unit).unwrap().post
}

fn holding(game: &Game, units: &[hecs::Entity]) -> usize {
    units
        .iter()
        .filter(|&&unit| post(game, unit).is_some_and(|p| p.phase == PostPhase::Hold))
        .count()
}

fn run(game: &mut Game, ticks: usize) {
    for _ in 0..ticks {
        game.update();
    }
}

/// Posts clear of walls, inside the map, apart from each other and in sight of
/// the point the formation is built on
fn assert_valid_posts(game: &Game, units: &[hecs::Entity], anchor: SimVec2) {
    let radius = s!(1.6);
    let posts: Vec<_> = units
        .iter()
        .map(|&unit| post(game, unit).expect("post").position)
        .collect();
    for (i, &p) in posts.iter().enumerate() {
        assert_eq!(game.map.collide(p, radius), p, "{p} overlaps a wall");
        assert!(p.x >= radius && p.y >= radius, "{p} outside the map");
        assert!(p.x <= game.map_border.x - radius && p.y <= game.map_border.y - radius);
        assert!(game.map.can_see(anchor, p), "{p} is out of sight");
        for &q in &posts[..i] {
            let min = radius + radius + AVOID_MARGIN;
            assert!(p.distance(q) > min, "{p} and {q} are too close");
        }
    }
}

#[test]
fn slots_are_open_apart_and_in_sight() {
    // open ground, beside a wall, inside a wall, in a map corner and a corridor
    for destination in [(500, 180), (306, 180), (324, 180), (636, 4), (500, 340)] {
        let mut game = Game::new(SimVec2::from_ints(640, 360));
        game.map.fill_rect(
            SimVec2::from_ints(320, 40),
            SimVec2::from_ints(328, 320),
            Tile::Wall,
        );
        game.map.fill_rect(
            SimVec2::from_ints(360, 320),
            SimVec2::from_ints(640, 328),
            Tile::Wall,
        );
        let team = game.spawn_team();
        let units = block(&mut game, team, SimVec2::from_ints(40, 40), 200);
        let destination = SimVec2::from_ints(destination.0, destination.1);
        game.order(units.iter().copied(), destination, false);

        let anchor = game.navigation.orders[&0].anchor;
        assert_valid_posts(&game, &units, anchor);
    }
}

#[test]
fn unreachable_tiles_get_no_slot() {
    let mut game = Game::new(SimVec2::from_ints(320, 320));
    // a sealed room with space for far fewer units than are sent
    let room = (SimVec2::from_ints(200, 200), SimVec2::from_ints(240, 240));
    for (min, max) in [
        ((192, 192), (248, 200)),
        ((192, 240), (248, 248)),
        ((192, 200), (200, 240)),
        ((240, 200), (248, 240)),
    ] {
        game.map.fill_rect(
            SimVec2::from_ints(min.0, min.1),
            SimVec2::from_ints(max.0, max.1),
            Tile::Wall,
        );
    }
    let team = game.spawn_team();
    let units = block(&mut game, team, SimVec2::from_ints(40, 40), 200);
    game.order(units.iter().copied(), SimVec2::from_ints(220, 220), false);

    let posted: Vec<_> = units
        .iter()
        .copied()
        .filter(|&unit| post(&game, unit).is_some())
        .collect();
    assert!(!posted.is_empty() && posted.len() < units.len());
    for &unit in &posted {
        let p = post(&game, unit).unwrap().position;
        assert!(p.x > room.0.x && p.y > room.0.y && p.x < room.1.x && p.y < room.1.y);
    }
}

#[test]
fn units_keep_their_places_by_rank() {
    let mut game = Game::new(SimVec2::from_ints(320, 320));
    let team = game.spawn_team();
    let units = block(&mut game, team, SimVec2::from_ints(40, 154), 16);
    // straight ahead of the centroid, so the ranks are the columns of the block
    game.order(units.iter().copied(), SimVec2::from_ints(246, 160), false);

    for &a in &units {
        for &b in &units {
            let (pa, pb) = (position(&game, a), position(&game, b));
            let (qa, qb) = (
                post(&game, a).unwrap().position,
                post(&game, b).unwrap().position,
            );
            if pa.x > pb.x {
                assert!(qa.x >= qb.x);
            }
            if pa.x == pb.x && pa.y > pb.y {
                assert!(qa.y > qb.y && qa.x == qb.x);
            }
        }
    }
}

#[test]
fn only_the_last_order_forms_up_and_new_orders_clear_the_post() {
    let (mut game, _, unit) = one_unit(SimVec2::from_ints(320, 320), SimVec2::from_ints(40, 40));
    let (first, second) = (SimVec2::from_ints(200, 40), SimVec2::from_ints(200, 200));
    game.order([unit], first, false);
    assert_eq!(post(&game, unit).unwrap().position, first);
    game.order([unit], second, true);
    assert_eq!(post(&game, unit).unwrap().position, second);
    assert_eq!(post(&game, unit).unwrap().order, 1);

    run(&mut game, 20);
    // still on the way to the waypoint
    assert_eq!(post(&game, unit).unwrap().phase, PostPhase::Travel);

    game.order([unit], first, false);
    assert_eq!(post(&game, unit).unwrap().position, first);
    game.clear_orders([unit]);
    assert!(post(&game, unit).is_none());
}

/// A formation of 100 units that has had time to settle
fn formed() -> (Game, Vec<hecs::Entity>) {
    let mut game = Game::new(SimVec2::from_ints(640, 360));
    let team = game.spawn_team();
    let units = block(&mut game, team, SimVec2::from_ints(100, 160), 100);
    game.order(units.iter().copied(), SimVec2::from_ints(400, 180), false);
    run(&mut game, 600);
    (game, units)
}

#[test]
fn units_settle_on_their_posts_without_jitter() {
    let (mut game, units) = formed();
    assert_eq!(holding(&game, &units), units.len());

    for &unit in &units {
        assert_eq!(position(&game, unit), post(&game, unit).unwrap().position);
    }

    let before: Vec<_> = units.iter().map(|&u| position(&game, u)).collect();
    for _ in 0..100 {
        game.update();
        assert_eq!(holding(&game, &units), units.len());
    }
    for (&unit, &was) in units.iter().zip(&before) {
        assert!(position(&game, unit).distance(was) < s!(0.1));
        assert_eq!(game.entities.get::<&Mass>(unit).unwrap().0, s!(1));
    }
}

#[test]
fn units_on_each_others_posts_trade_them() {
    let (mut game, units) = formed();
    let (a, b) = (units[0], units[99]);
    let (pa, pb) = (position(&game, a), position(&game, b));
    game.entities.get::<&mut Position>(a).unwrap().0 = pb;
    game.entities.get::<&mut Position>(b).unwrap().0 = pa;

    run(&mut game, 200);

    assert_eq!(post(&game, a).unwrap().position, pb);
    assert_eq!(post(&game, b).unwrap().position, pa);
    assert_eq!(holding(&game, &units), units.len());
}

#[test]
fn a_pushed_unit_returns_to_its_post() {
    let (mut game, units) = formed();
    let unit = units[0];
    game.entities.get::<&mut Position>(unit).unwrap().0 = SimVec2::from_ints(520, 60);

    run(&mut game, 400);

    // it may have traded posts on the way back
    let target = post(&game, unit).unwrap().position;
    assert_eq!(position(&game, unit), target);
    assert_eq!(holding(&game, &units), units.len());
}

#[test]
fn a_unit_pushed_behind_a_wall_returns_by_the_flow_field() {
    let (mut game, units) = formed();
    let unit = units[0];
    game.map.fill_rect(
        SimVec2::from_ints(320, 120),
        SimVec2::from_ints(328, 240),
        Tile::Wall,
    );
    game.rebuild_flow_fields();
    game.entities.get::<&mut Position>(unit).unwrap().0 = SimVec2::from_ints(290, 180);

    game.update();
    assert_eq!(post(&game, unit).unwrap().phase, PostPhase::Travel);
    run(&mut game, 600);

    // it may have traded posts on the way back
    let target = post(&game, unit).unwrap().position;
    assert_eq!(position(&game, unit), target);
    assert_eq!(holding(&game, &units), units.len());
}

#[test]
fn a_wall_built_over_a_post_forms_the_order_up_again() {
    let (mut game, units) = formed();
    let covered = post(&game, units[0]).unwrap().position;
    game.set_tile(covered, Tile::Wall);
    run(&mut game, 600);

    let anchor = game.navigation.orders[&0].anchor;
    assert_valid_posts(&game, &units, anchor);
    assert!(holding(&game, &units) >= units.len() * 95 / 100);
}

/// Two crossing formations, one of which gets scattered, as hashes per tick
fn formation_run() -> Vec<u64> {
    let mut game = Game::new(SimVec2::from_ints(640, 360));
    let teams = [(100, 160, 500), (500, 160, 100)].map(|(x, y, goal)| {
        let team = game.spawn_team();
        let units = block(&mut game, team, SimVec2::from_ints(x, y), 100);
        game.order(units.iter().copied(), SimVec2::from_ints(goal, 180), false);
        units
    });

    (0..500)
        .map(|tick| {
            if tick == 350 {
                for &unit in teams[0].iter().step_by(7) {
                    game.entities.get::<&mut Position>(unit).unwrap().0 =
                        SimVec2::from_ints(320, 20);
                }
            }
            game.update();
            game.state_hash()
        })
        .collect()
}

#[test]
fn formations_are_deterministic() {
    let on = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(formation_run)
    };
    assert_eq!(on(1), on(4));
}

#[test]
fn state_hash_covers_posts() {
    let (mut game, _, unit) = one_unit(SimVec2::from_ints(320, 320), SimVec2::from_ints(40, 40));
    game.order([unit], SimVec2::from_ints(200, 40), false);
    let before = game.state_hash();
    game.entities
        .get::<&mut Tasks>(unit)
        .unwrap()
        .post
        .as_mut()
        .unwrap()
        .position += SimVec2::X;
    assert_ne!(before, game.state_hash());
}

#[test]
fn game_profilers_are_lazy_and_reusable_after_drain() {
    let mut game = Game::new(SimVec2::from_ints(64, 64));
    assert!(game.take_profilers().is_empty());
    let mut calls = 0;
    let team = measure!(game, spawn_team());
    let unit = measure!(
        game,
        spawn_unit(
            {
                calls += 1;
                SimVec2::from_ints(16, 16)
            },
            TeamMember(team)
        )
    );
    assert_eq!(calls, 1);
    assert!(game.entities.contains(unit));
    for _ in 0..2 {
        game.update();
    }
    let before = game.state_hash();
    let profiles = game.take_profilers();
    assert_eq!(game.state_hash(), before);
    assert_eq!(profiles["spawn_team"].sample_count(), 1);
    assert_eq!(profiles["spawn_unit"].sample_count(), 1);
    assert_eq!(profiles["rebuild_spacial_grid"].sample_count(), 6);
    assert_eq!(profiles["resolve_collisions"].sample_count(), 4);
    assert_eq!(profiles["update_flow_fields"].sample_count(), 2);
    assert!(game.take_profilers().is_empty());

    game.update();
    let profiles = game.take_profilers();
    assert_eq!(profiles["rebuild_spacial_grid"].sample_count(), 3);
    assert_eq!(profiles["update_economic_fields"].sample_count(), 1);
    assert!(!profiles.contains_key("spawn_team"));
}
