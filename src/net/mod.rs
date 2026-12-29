//! Deterministic lockstep over renet: only commands cross the network

mod client;
mod protocol;
mod server;
#[cfg(test)]
mod tests;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub use client::Client;
pub use protocol::Start;
pub use server::Server;

pub const DEFAULT_PORT: u16 = 5000;

fn unix_time() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock before 1970")
}
