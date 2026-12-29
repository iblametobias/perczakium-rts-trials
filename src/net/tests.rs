use std::{
    thread,
    time::{Duration, Instant},
};

use super::{Client, Server};
use crate::{
    example::{Config, TestWorld},
    game::Command,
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
                *world = client.start().map(|start| TestWorld::new(start.config));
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
                    }
                }
            }
            client.flush().unwrap();
        }
        thread::sleep(Duration::from_millis(1));
    }

    assert_eq!(hashes[0], hashes[1]);
    assert!(clients.iter().all(|c| c.desync.is_none()));
}
