use std::{
    thread,
    time::{Duration, Instant},
};

use super::{Client, Server};
use crate::{
    example::{Config, TestWorld},
    game::{BuildingKind, BuildingTask, BuildingType, Command},
    s,
    sim_math::SimVec2,
};

#[test]
fn two_peers_stay_identical() {
    const TICKS: usize = 100;

    let config = Config {
        units_per_team: 25,
        ..Config::default()
    };
    let server = Server::spawn("127.0.0.1:0".parse().unwrap(), 2, config).unwrap();
    let mut clients: Vec<_> = (0..2)
        .map(|_| Client::connect(server.address()).unwrap())
        .collect();
    let mut worlds: [Option<TestWorld>; 2] = [None, None];
    let mut hashes = [Vec::new(), Vec::new()];
    let deadline = Instant::now() + Duration::from_secs(60);

    while hashes.iter().any(|h| h.len() < TICKS) {
        assert!(Instant::now() < deadline, "timed out");
        for ((client, world), hashes) in clients.iter_mut().zip(&mut worlds).zip(&mut hashes) {
            client.poll().unwrap();
            if world.is_none() {
                *world = client.start().map(|start| TestWorld::with_starting_units(start.config));
            }
            if let Some(world) = world {
                let player = client.start().unwrap().player;
                while hashes.len() < TICKS && client.step(world) {
                    hashes.push(world.game.state_hash());
                    if hashes.len() == 20 {
                        // every unit on the map, only the player's own may obey
                        client.send_command(&Command::Order {
                            units: world.units.concat(),
                            destination: SimVec2::new(s!(600) + s!(300) * player as i64, s!(300)),
                            append: false,
                        });
                        // Queue the player's own producer, then try another team's producer.
                        for owner in [player, (player + 1) % world.teams.len()] {
                            let building = world.game.buildings().iter().find(|b| b.team == world.teams[owner] && matches!(b.kind, BuildingKind::Producer { .. })).unwrap().id;
                            client.send_command(&Command::QueueBuildingTasks {
                                team: world.teams[player], buildings: vec![building, building], task: BuildingTask::MakeUnit, count: 3,
                            });
                        }
                        // Each peer places a building, plus a spoofed placement for another team.
                        client.send_command(&Command::PlaceBuilding {
                            team: world.teams[player],
                            center: SimVec2::from_ints(80 + 80 * player as i32, 80),
                            kind: BuildingType::Warehouse,
                        });
                        client.send_command(&Command::PlaceBuilding {
                            team: world.teams[(player + 1) % world.teams.len()],
                            center: SimVec2::from_ints(80 + 80 * player as i32, 160),
                            kind: BuildingType::Producer,
                        });
                    }
                }
            }
            client.flush().unwrap();
        }
        thread::sleep(Duration::from_millis(1));
    }

    for world in worlds.iter().flatten() {
        assert_eq!(world.game.buildings().len(), 10);
        for player in 0..2 {
            let center = SimVec2::from_ints(80 + 80 * player as i32, 80);
            let min = world.game.building_min(center);
            assert!(world.game.buildings().iter().any(|b| b.team == world.teams[player] && b.min == min));
            let spoofed = world.game.building_min(SimVec2::from_ints(80 + 80 * player as i32, 160));
            assert!(!world.game.buildings().iter().any(|b| b.min == spoofed));
        }
    }
    assert_eq!(hashes[0], hashes[1]);
    assert!(clients.iter().all(|c| c.desync.is_none()));
}

#[test]
fn seeded_two_player_match_starts_with_only_two_bases() {
    let config = Config { width: 960, height: 544, units_per_team: 25 };
    let server = Server::spawn("127.0.0.1:0".parse().unwrap(), 2, config).unwrap();
    let mut clients: Vec<_> = (0..2).map(|_| Client::connect(server.address()).unwrap()).collect();
    let mut worlds: [Option<TestWorld>; 2] = [None, None];
    let mut hashes = [Vec::new(), Vec::new()];
    let deadline = Instant::now() + Duration::from_secs(30);
    while hashes.iter().any(|h| h.len() < 65) {
        assert!(Instant::now() < deadline, "timed out");
        for ((client, world), hashes) in clients.iter_mut().zip(&mut worlds).zip(&mut hashes) {
            client.poll().unwrap();
            if world.is_none() {
                *world = client.start().map(|start| {
                    assert_eq!(start.players, 2);
                    let world = TestWorld::with_players(start.config, start.players, start.seed);
                    assert_eq!(world.game.buildings().len(), 6);
                    assert!(!world.game.is_active(world.teams[2]));
                    world
                });
            }
            if let Some(world) = world {
                let player = client.start().unwrap().player;
                let team = world.teams[player];
                while hashes.len() < 65 && client.step(world) {
                    hashes.push(world.game.state_hash());
                    if hashes.len() == 5 {
                        let producer = world.game.buildings().iter().find(|b| b.team == team && matches!(b.kind, BuildingKind::Producer { .. })).unwrap();
                        let id = producer.id;
                        let rally = producer.min + SimVec2::from_ints(16, 48);
                        client.send_command(&Command::Rally { team, buildings:vec![id], destination:rally });
                        client.send_command(&Command::QueueBuildingTasks { team, buildings:vec![id], task:BuildingTask::MakeUnit, count:1 });
                    }
                    if hashes.len() == 55 && player == 0 {
                        let hq = world.game.buildings().iter().find(|b| b.team == team && matches!(b.kind, BuildingKind::Headquarters)).unwrap().id;
                        client.send_command(&Command::DeleteBuildings { team, buildings:vec![hq] });
                    }
                }
            }
            client.flush().unwrap();
        }
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(hashes[0], hashes[1]);
    for world in worlds.iter().flatten() {
        assert_eq!(world.game.winner(), Some(world.teams[1]));
        assert_eq!(world.game.buildings().len(), 5);
    }
}
