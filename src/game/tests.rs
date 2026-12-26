use std::{sync::mpsc, time::Duration};

use macroquad::{color, math::{Vec2, vec2}};

use crate::map::{TILE_SIZE, Tile};

use super::{APPLY_DELAY, Command, Game, Position, Tasks, TeamMember, Velocity, flow::{FlowBatch, MAX_BATCH}};

const DT: Duration = Duration::from_millis(50);

fn one_unit(map_size: Vec2, start: Vec2) -> (Game, hecs::Entity, hecs::Entity) {
    let mut game = Game::new(map_size);
    let team = game.spawn_team(color::RED);
    let unit = game.spawn_unit(start, TeamMember(team));
    (game, team, unit)
}

fn step(game: &mut Game, unit: hecs::Entity) -> Vec2 {
    game.update(DT);
    game.entities.get::<&Position>(unit).unwrap().0
}

#[test]
fn field_is_held_until_its_tick() {
    let start = vec2(160.0, 160.0);
    let (mut game, team, unit) = one_unit(vec2(320.0, 320.0), start);
    game.set_task(vec2(300.0, 160.0), team);

    game.update(DT);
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
    let start = vec2(160.0, 160.0);
    let (mut game, team, unit) = one_unit(vec2(320.0, 320.0), start);
    game.set_task(vec2(300.0, 160.0), team);
    game.update(DT);

    // hand the real result over long after its tick is reached
    let real = game.batch.take().unwrap();
    let (sender, fields) = mpsc::channel();
    std::thread::spawn(move || {
        let built = real.fields.recv().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        sender.send(built).unwrap();
    });
    game.batch = Some(FlowBatch { apply_tick: real.apply_tick, input_hash: real.input_hash, fields });

    for _ in 1..APPLY_DELAY {
        assert_eq!(step(&mut game, unit), start);
    }
    assert!(step(&mut game, unit).x > start.x);
    assert_eq!(game.flow_batch_stats(), (1, 1));
}

#[test]
fn cancelled_order_never_applies() {
    let start = vec2(160.0, 160.0);
    let (mut game, team, unit) = one_unit(vec2(320.0, 320.0), start);
    game.set_task(vec2(300.0, 160.0), team);
    game.update(DT);
    game.unset_task(team);

    for _ in 0..APPLY_DELAY * 4 {
        assert_eq!(step(&mut game, unit), start);
    }
}

#[test]
fn replaced_order_never_applies() {
    let start = vec2(160.0, 160.0);
    for cancel_first in [false, true] {
        let (mut game, team, unit) = one_unit(vec2(320.0, 320.0), start);
        game.set_task(vec2(300.0, 160.0), team);
        game.update(DT);
        if cancel_first { game.unset_task(team); }
        game.set_task(vec2(20.0, 160.0), team);

        // the second batch leaves when the stale one is due
        for _ in 1..2 * APPLY_DELAY {
            assert_eq!(step(&mut game, unit), start);
        }
        assert!(step(&mut game, unit).x < start.x);
    }
}

fn position(game: &Game, unit: hecs::Entity) -> Vec2 {
    game.entities.get::<&Position>(unit).unwrap().0
}

fn queued(game: &Game, unit: hecs::Entity) -> usize {
    game.entities.get::<&Tasks>(unit).unwrap().queue.len()
}

fn block(game: &mut Game, team: hecs::Entity, corner: Vec2, count: usize) -> Vec<hecs::Entity> {
    let side = (count as f32).sqrt().ceil() as usize;
    (0..count)
        .map(|i| game.spawn_unit(corner + vec2((i % side) as f32, (i / side) as f32) * 4.0, TeamMember(team)))
        .collect()
}

#[test]
fn only_ordered_units_move() {
    let start = vec2(40.0, 40.0);
    let (mut game, team, unit) = one_unit(vec2(320.0, 320.0), start);
    let idle = game.spawn_unit(vec2(40.0, 280.0), TeamMember(team));
    game.order([unit], vec2(200.0, 40.0), false);

    for _ in 0..40 { game.update(DT); }

    assert!(position(&game, unit).x > start.x);
    assert_eq!(position(&game, idle), vec2(40.0, 280.0));
}

#[test]
fn queued_waypoints_are_visited_in_order_without_stopping() {
    let (first, second) = (vec2(200.0, 40.0), vec2(200.0, 200.0));
    let (mut game, _, unit) = one_unit(vec2(320.0, 320.0), vec2(40.0, 40.0));
    game.order([unit], first, false);
    game.order([unit], second, true);

    let mut switched = false;
    for tick in 0..600 {
        game.update(DT);
        if !switched && queued(&game, unit) == 1 {
            switched = true;
            assert!(position(&game, unit).distance(first) <= TILE_SIZE + 1.0);
        }
        if (60..220).contains(&tick) {
            let speed = game.entities.get::<&Velocity>(unit).unwrap().0.length();
            assert!(speed > 10.0, "slowed to {speed} on tick {tick}");
        }
    }

    assert!(switched);
    assert!(position(&game, unit).distance(second) < TILE_SIZE);
}

#[test]
fn a_new_order_replaces_the_queue_and_clearing_stops() {
    let (mut game, _, unit) = one_unit(vec2(320.0, 320.0), vec2(160.0, 160.0));
    game.order([unit], vec2(300.0, 160.0), false);
    game.order([unit], vec2(300.0, 300.0), true);
    game.order([unit], vec2(20.0, 160.0), false);
    assert_eq!(queued(&game, unit), 1);

    game.order([unit], vec2(20.0, 20.0), true);
    for _ in 0..40 { game.update(DT); }
    game.clear_orders([unit]);
    assert_eq!(queued(&game, unit), 0);

    // momentum runs out, then nothing moves it
    for _ in 0..200 { game.update(DT); }
    let rest = position(&game, unit);
    for _ in 0..40 { game.update(DT); }
    assert!(position(&game, unit).distance(rest) < 0.01);
    assert!(game.orders.is_empty() && game.flows.is_empty());
}

#[test]
fn a_whole_group_moves_on_from_a_waypoint() {
    let mut game = Game::new(vec2(640.0, 360.0));
    let team = game.spawn_team(color::RED);
    let units = block(&mut game, team, vec2(40.0, 40.0), 400);
    game.order(units.iter().copied(), vec2(320.0, 80.0), false);
    game.order(units.iter().copied(), vec2(560.0, 280.0), true);

    for _ in 0..1500 { game.update(DT); }

    let stuck = units.iter().filter(|&&unit| queued(&game, unit) > 1).count();
    assert_eq!(stuck, 0);
}

#[test]
fn many_orders_are_built_over_several_batches() {
    let mut game = Game::new(vec2(320.0, 320.0));
    let team = game.spawn_team(color::RED);
    let units = block(&mut game, team, vec2(40.0, 40.0), MAX_BATCH * 2 + 1);
    for (i, &unit) in units.iter().enumerate() {
        game.order([unit], vec2(280.0, 20.0 + 14.0 * i as f32), false);
    }

    for _ in 0..APPLY_DELAY * 3 + 1 { game.update(DT); }

    assert_eq!(game.flows.len(), units.len());
}

/// Orders, cancellations and wall edits while batches are in flight
fn scripted_run() -> Vec<u64> {
    let mut game = Game::new(vec2(640.0, 360.0));
    game.map.fill_rect(vec2(312.0, 80.0), vec2(328.0, 280.0), Tile::Wall);

    let corners = [vec2(80.0, 80.0), vec2(560.0, 280.0), vec2(80.0, 280.0), vec2(560.0, 80.0)];
    let teams = corners.map(|corner| {
        let team = game.spawn_team(color::RED);
        for i in 0..100 {
            let offset = vec2((i % 10) as f32, (i / 10) as f32) * 4.0;
            game.spawn_unit(corner + offset, TeamMember(team));
        }
        team
    });
    for i in 0..4 {
        game.queue_next_command(Command::SetTeamTask { team: teams[i], destination: corners[i ^ 1] }).unwrap();
    }

    let mut hashes = Vec::new();
    for tick in 0..300 {
        if tick % 7 == 0 {
            let x = 100.0 + (tick / 7 % 40) as f32 * 8.0;
            game.queue_next_command(Command::SetTile { position: vec2(x, 180.0), tile: Tile::Wall }).unwrap();
        }
        if tick == 41 {
            game.queue_next_command(Command::SetTeamTask { team: teams[0], destination: corners[2] }).unwrap();
        }
        if tick == 42 {
            game.queue_next_command(Command::ClearTeamTask { team: teams[1] }).unwrap();
        }
        if tick == 90 {
            game.queue_next_command(Command::SetTeamTask { team: teams[1], destination: corners[0] }).unwrap();
        }
        if tick == 100 {
            let mut units = game.team_units(teams[2]);
            units.sort_unstable();
            let half: Vec<_> = units.into_iter().step_by(2).collect();
            game.queue_next_command(Command::Order { units: half.clone(), destination: corners[3], append: false }).unwrap();
            game.queue_next_command(Command::Order { units: half, destination: corners[0], append: true }).unwrap();
        }
        game.update(DT);
        hashes.push(game.state_hash());
    }
    hashes
}

#[test]
fn identical_runs_are_bit_identical() {
    let run = |threads| {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(scripted_run)
    };
    let single = run(1);
    let multiple = run(4);
    for (tick, (a, b)) in single.iter().zip(&multiple).enumerate() {
        assert_eq!(a, b, "state hash diverged at tick {}", tick + 1);
    }
    assert_eq!(single, run(4));
}

#[test]
fn commands_are_applied_only_at_their_tick_in_submission_order() {
    let (mut game, _, unit) = one_unit(vec2(320.0, 320.0), vec2(40.0, 40.0));
    let order = Command::Order { units: vec![unit, unit], destination: vec2(200.0, 40.0), append: false };
    let err = game.queue_command(0, order.clone()).unwrap_err();
    assert_eq!(err.current_tick, 0);
    assert_eq!(err.command_tick, 0);
    game.queue_command(2, order.clone()).unwrap();
    game.queue_command(2, Command::ClearOrders { units: vec![unit] }).unwrap();
    game.queue_command(3, order).unwrap();

    game.update(DT);
    assert_eq!(game.current_tick(), 1);
    assert_eq!(queued(&game, unit), 0);
    game.update(DT);
    assert_eq!(queued(&game, unit), 0);
    assert!(game.orders.is_empty());
    assert!(game.queue_command(2, Command::ClearOrders { units: vec![unit] }).is_err());

    game.update(DT);
    assert_eq!(queued(&game, unit), 1);
}

#[test]
fn state_hash_canonicalizes_command_recipients() {
    let (mut first, team, a) = one_unit(vec2(320.0, 320.0), vec2(40.0, 40.0));
    let b = first.spawn_unit(vec2(48.0, 40.0), TeamMember(team));
    let (mut second, team, c) = one_unit(vec2(320.0, 320.0), vec2(40.0, 40.0));
    let d = second.spawn_unit(vec2(48.0, 40.0), TeamMember(team));
    assert_eq!(first.state_hash(), second.state_hash());
    first.queue_next_command(Command::ClearOrders { units: vec![b, a, b] }).unwrap();
    assert_ne!(first.state_hash(), second.state_hash());
    second.queue_next_command(Command::ClearOrders { units: vec![c, d] }).unwrap();
    assert_eq!(first.state_hash(), second.state_hash());
}

#[test]
fn state_hash_tracks_simulation_ticks() {
    let mut game = Game::new(vec2(320.0, 320.0));
    let before = game.state_hash();
    game.update(DT);
    assert_ne!(before, game.state_hash());
}
