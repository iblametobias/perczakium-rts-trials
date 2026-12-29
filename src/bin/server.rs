//! Headless relay, for when every player uses `--join`

use perczakium_rts_trials::{
    example::{Config, TEAM_COUNT},
    net::{DEFAULT_PORT, Server},
};

fn main() {
    let players = std::env::args()
        .nth(1)
        .map_or(Some(2), |n| n.parse().ok())
        .filter(|n| (1..=TEAM_COUNT).contains(n));
    let Some(players) = players else {
        eprintln!("usage: server [players, 1-{TEAM_COUNT}]");
        std::process::exit(2);
    };

    let address = ([0, 0, 0, 0], DEFAULT_PORT).into();
    let _server = match Server::spawn(address, players, Config::default()) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    eprintln!("UDP {DEFAULT_PORT}, waiting for {players} players");
    loop {
        std::thread::park();
    }
}
