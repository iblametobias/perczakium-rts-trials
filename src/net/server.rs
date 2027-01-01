//! Relay server: owns the tick clock and the command order, never simulates

use std::{
    collections::BTreeMap,
    io,
    net::{SocketAddr, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use renet::{ClientId, ConnectionConfig, DefaultChannel, RenetServer, ServerEvent};
use renet_netcode::{NetcodeServerTransport, ServerAuthentication, ServerConfig};

use super::{
    protocol::{ClientMessage, Frame, PROTOCOL_ID, ServerMessage, Start},
    unix_time,
};
use crate::{example::Config, game::Command, update_manager::TICK_TIME};

/// How far the server runs ahead of the slowest peer before it waits
const MAX_LAG: u64 = 60;
/// Flood limit, per player and tick
const MAX_COMMANDS: usize = 64;

/// Runs on its own thread until dropped
pub struct Server {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Starts ticking once `players` clients have connected
    pub fn spawn(address: SocketAddr, players: usize, config: Config) -> io::Result<Self> {
        if !(1..=crate::example::TEAM_COUNT).contains(&players) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid player count",
            ));
        }
        let socket = UdpSocket::bind(address)?;
        let address = socket.local_addr()?;
        let transport = NetcodeServerTransport::new(
            ServerConfig {
                current_time: unix_time(),
                max_clients: players,
                protocol_id: PROTOCOL_ID,
                public_addresses: vec![address],
                authentication: ServerAuthentication::Unsecure,
            },
            socket,
        )?;

        let stop = Arc::new(AtomicBool::new(false));
        let relay = Relay {
            renet: RenetServer::new(ConnectionConfig::default()),
            transport,
            players,
            config,
            peers: Vec::new(),
            tick: 0,
            pending: Vec::new(),
            hashes: BTreeMap::new(),
            desynced: false,
        };
        let flag = stop.clone();
        let thread = thread::spawn(move || relay.run(&flag));

        Ok(Self {
            address,
            stop,
            thread: Some(thread),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Peer {
    id: ClientId,
    /// Last tick it reported
    done: u64,
    commands_this_tick: usize,
    connected: bool,
}

struct Relay {
    renet: RenetServer,
    transport: NetcodeServerTransport,
    players: usize,
    config: Config,
    /// Indexed by player; empty until the game starts
    peers: Vec<Peer>,
    tick: u64,
    pending: Vec<(usize, Command)>,
    /// First hash reported for each tick
    hashes: BTreeMap<u64, u64>,
    desynced: bool,
}

impl Relay {
    fn run(mut self, stop: &AtomicBool) {
        let mut last = Instant::now();
        let mut next_tick = Instant::now();

        while !stop.load(Ordering::Relaxed) {
            let dt = last.elapsed();
            last = Instant::now();
            self.renet.update(dt);
            if let Err(error) = self.transport.update(dt, &mut self.renet) {
                eprintln!("server transport: {error}");
            }

            self.handle_events();
            self.receive();

            if self.peers.is_empty() {
                if self.renet.connected_clients() == self.players {
                    self.start();
                    next_tick = Instant::now();
                }
            } else if Instant::now() >= next_tick && !self.waiting_for_slowest() {
                self.send_frame();
                // after a stall, resume at the normal rate instead of bursting
                let now = Instant::now();
                next_tick += TICK_TIME;
                if next_tick <= now {
                    next_tick = now + TICK_TIME;
                }
            }

            self.transport.send_packets(&mut self.renet);
            thread::sleep(Duration::from_millis(1));
        }

        self.transport.disconnect_all(&mut self.renet);
    }

    fn handle_events(&mut self) {
        while let Some(event) = self.renet.get_event() {
            match event {
                // no late joining: that needs a state snapshot
                ServerEvent::ClientConnected { client_id } if !self.peers.is_empty() => {
                    self.renet.disconnect(client_id);
                }
                ServerEvent::ClientConnected { .. } => {
                    let connected = self.renet.connected_clients();
                    eprintln!("player connected ({connected}/{})", self.players);
                }
                ServerEvent::ClientDisconnected { client_id, reason } => {
                    if let Some(peer) = self.peers.iter_mut().find(|p| p.id == client_id) {
                        peer.connected = false;
                        eprintln!("player left: {reason}");
                    }
                }
            }
        }
    }

    fn start(&mut self) {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let mut ids = self.renet.clients_id();
        ids.sort_unstable();
        for (player, id) in ids.into_iter().enumerate() {
            self.peers.push(Peer {
                id,
                done: 0,
                commands_this_tick: 0,
                connected: true,
            });
            let message = ServerMessage::Start(Start {
                player,
                config: self.config,
                players: self.players,
                seed,
                ruleset: crate::game::stats().fingerprint,
            });
            self.renet
                .send_message(id, DefaultChannel::ReliableOrdered, message.encode());
        }
    }

    fn receive(&mut self) {
        for (player, peer) in self.peers.iter_mut().enumerate() {
            while let Some(bytes) = self
                .renet
                .receive_message(peer.id, DefaultChannel::ReliableOrdered)
            {
                match ClientMessage::decode(&bytes) {
                    Some(ClientMessage::Command(command)) => {
                        if peer.commands_this_tick < MAX_COMMANDS {
                            peer.commands_this_tick += 1;
                            self.pending.push((player, command));
                        }
                    }
                    Some(ClientMessage::Progress { tick, hash }) => {
                        peer.done = tick;
                        if *self.hashes.entry(tick).or_insert(hash) != hash && !self.desynced {
                            self.desynced = true;
                            eprintln!("desync at tick {tick}");
                            self.renet.broadcast_message(
                                DefaultChannel::ReliableOrdered,
                                ServerMessage::Desync { tick }.encode(),
                            );
                        }
                    }
                    None => self.renet.disconnect(peer.id),
                }
            }
        }
    }

    fn waiting_for_slowest(&self) -> bool {
        self.peers
            .iter()
            .filter(|peer| peer.connected)
            .any(|peer| self.tick >= peer.done + MAX_LAG)
    }

    fn send_frame(&mut self) {
        self.tick += 1;
        let frame = ServerMessage::Frame(Frame {
            tick: self.tick,
            commands: std::mem::take(&mut self.pending),
        });
        self.renet
            .broadcast_message(DefaultChannel::ReliableOrdered, frame.encode());

        for peer in &mut self.peers {
            peer.commands_this_tick = 0;
        }
        let oldest = self.tick.saturating_sub(MAX_LAG * 4);
        self.hashes = self.hashes.split_off(&oldest);
    }
}
