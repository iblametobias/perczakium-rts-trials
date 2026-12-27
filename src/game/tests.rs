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
    APPLY_DELAY, Command, Game, Position, Tasks, TeamMember, Velocity,
    flow::{FlowBatch, MAX_BATCH},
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
    let real = game.batch.take().unwrap();
    let (sender, fields) = mpsc::channel();
    std::thread::spawn(move || {
        let built = real.fields.recv().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        sender.send(built).unwrap();
    });
    game.batch = Some(FlowBatch {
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
        assert!(step(&mut game, unit).x < start.x);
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
    assert!(game.orders.is_empty() && game.flows.is_empty());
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

    assert_eq!(game.flows.len(), units.len());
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

/// Recorded on x86_64 Linux. Update it only when a change is meant to alter the simulation.
const REPLAY_DIGEST: u64 = 0xe5d0_b548_8ef6_1311;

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
    assert_eq!(
        digest, REPLAY_DIGEST,
        "replay differs from the recorded one: got {digest:#018x}"
    );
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
    assert!(game.orders.is_empty());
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
