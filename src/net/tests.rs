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
                *world = client
                    .start()
                    .map(|start| TestWorld::with_starting_units(start.config));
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
                            let building = world
                                .game
                                .buildings()
                                .find(|b| {
                                    b.team == world.teams[owner]
                                        && matches!(b.kind, BuildingKind::Producer { .. })
                                })
                                .unwrap()
                                .id;
                            client.send_command(&Command::QueueBuildingTasks {
                                team: world.teams[player],
                                buildings: vec![building, building],
                                task: BuildingTask::MakeUnit,
                                count: 3,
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
            assert!(
                world
                    .game
                    .buildings()
                    .any(|b| b.team == world.teams[player] && b.min == min)
            );
            let spoofed = world
                .game
                .building_min(SimVec2::from_ints(80 + 80 * player as i32, 160));
            assert!(!world.game.buildings().any(|b| b.min == spoofed));
        }
    }
    assert_eq!(hashes[0], hashes[1]);
    assert!(clients.iter().all(|c| c.desync.is_none()));
}

#[test]
fn seeded_two_player_match_starts_with_workers_and_hqs() {
    let config = Config {
        width: 960,
        height: 544,
        units_per_team: 25,
    };
    let server = Server::spawn("127.0.0.1:0".parse().unwrap(), 2, config).unwrap();
    let mut clients: Vec<_> = (0..2)
        .map(|_| Client::connect(server.address()).unwrap())
        .collect();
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
                    assert_eq!(world.game.buildings().len(), 2);
                    assert_eq!(world.units.iter().map(Vec::len).sum::<usize>(), 2);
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
                        let hq = world
                            .game
                            .buildings()
                            .find(|b| {
                                b.team == team && matches!(b.kind, BuildingKind::Headquarters)
                            })
                            .unwrap()
                            .id;
                        client.send_command(&Command::QueueBuildingTasks {
                            team,
                            buildings: vec![hq],
                            task: BuildingTask::MakeWorker,
                            count: 1,
                        });
                    }
                    if hashes.len() == 55 && player == 0 {
                        let hq = world
                            .game
                            .buildings()
                            .find(|b| {
                                b.team == team && matches!(b.kind, BuildingKind::Headquarters)
                            })
                            .unwrap()
                            .id;
                        client.send_command(&Command::DeleteBuildings {
                            team,
                            buildings: vec![hq],
                        });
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
        assert_eq!(world.game.buildings().len(), 1);
    }
}

#[test]
fn new_commands_respect_ownership_and_debug_is_disabled() {
    use crate::game::{Game, TeamMember};
    let mut g = Game::new(SimVec2::from_ints(320, 320));
    let team = g.spawn_team();
    let other = g.spawn_team();
    let own = g.spawn_unit(SimVec2::from_ints(20, 20), TeamMember(team));
    let foreign = g.spawn_unit(SimVec2::from_ints(40, 40), TeamMember(other));
    let destination = SimVec2::from_ints(80, 80);
    let restricted = super::client::restrict(
        &g,
        team,
        Command::Patrol {
            units: vec![foreign, own],
            destination,
            append: false,
        },
    );
    assert!(matches!(restricted,Some(Command::Patrol { units, .. }) if units==vec![own]));
    let restricted = super::client::restrict(
        &g,
        team,
        Command::HoldPosition {
            units: vec![own, foreign],
        },
    );
    assert!(matches!(restricted,Some(Command::HoldPosition { units }) if units==vec![own]));
    assert!(
        super::client::restrict(
            &g,
            team,
            Command::CancelBuildingTasks {
                team: other,
                buildings: vec![],
                count: 1
            }
        )
        .is_none()
    );
    assert!(
        super::client::restrict(
            &g,
            team,
            Command::SetTile {
                position: destination,
                tile: crate::map::Tile::Wall
            }
        )
        .is_none()
    );
    assert!(
        super::client::restrict(&g, team, Command::SetTeamTask { team, destination }).is_none()
    );
}
