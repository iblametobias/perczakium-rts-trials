use std::{
    collections::VecDeque,
    io::ErrorKind,
    net::{SocketAddr, UdpSocket},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use renet::{ConnectionConfig, DefaultChannel, RenetClient};
use renet_netcode::{ClientAuthentication, NetcodeClientTransport, NetcodeTransportError};

use super::{
    protocol::{ClientMessage, Frame, PROTOCOL_ID, ServerMessage, Start},
    unix_time,
};
use crate::{
    example::TestWorld,
    game::{Command, Game, TeamMember},
};

/// Ticks between state hash reports, has to stay well below the server's lag limit
const HASH_TICKS: usize = 20;

pub struct Client {
    renet: RenetClient,
    transport: NetcodeClientTransport,
    last: Instant,
    frames: VecDeque<Frame>,
    start: Option<Start>,
    /// First tick at which peers disagreed
    pub desync: Option<u64>,
}

impl Client {
    pub fn connect(server: SocketAddr) -> Result<Self, String> {
        let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        let transport = NetcodeClientTransport::new(
            unix_time(),
            ClientAuthentication::Unsecure {
                protocol_id: PROTOCOL_ID,
                client_id: nanos ^ u64::from(std::process::id()),
                server_addr: server,
                user_data: None,
            },
            socket,
        )
        .map_err(|e| e.to_string())?;

        Ok(Self {
            renet: RenetClient::new(ConnectionConfig::default()),
            transport,
            last: Instant::now(),
            frames: VecDeque::new(),
            start: None,
            desync: None,
        })
    }

    /// Receives, call once a frame
    pub fn poll(&mut self) -> Result<(), String> {
        let dt = self.last.elapsed();
        self.last = Instant::now();
        self.renet.update(dt);
        ignore_transient(self.transport.update(dt, &mut self.renet))?;

        while let Some(bytes) = self.renet.receive_message(DefaultChannel::ReliableOrdered) {
            match ServerMessage::decode(&bytes).ok_or("malformed server message")? {
                ServerMessage::Start(start) => {
                    if start.ruleset != crate::game::stats().fingerprint {
                        return Err(
                            "server and client unit stats differ; use the same data/units.json"
                                .into(),
                        );
                    }
                    self.start = Some(start);
                }
                ServerMessage::Frame(frame) => self.frames.push_back(frame),
                ServerMessage::Desync { tick } => self.desync = Some(tick),
            }
        }
        Ok(())
    }

    /// Sends, call once a frame after issuing commands
    pub fn flush(&mut self) -> Result<(), String> {
        ignore_transient(self.transport.send_packets(&mut self.renet))
    }

    pub fn start(&self) -> Option<Start> {
        self.start
    }

    /// Ticks received but not simulated yet
    pub fn ready(&self) -> usize {
        self.frames.len()
    }

    /// The command takes effect when it comes back in a frame
    pub fn send_command(&mut self, command: &Command) {
        self.send(ClientMessage::Command(command.clone()));
    }

    /// Simulates the next tick, if the server has sent it and its flow fields are built
    pub fn step(&mut self, scene: &mut TestWorld) -> bool {
        if !scene.game.can_update() {
            return false;
        }
        let Some(frame) = self.frames.pop_front() else {
            return false;
        };
        assert_eq!(
            frame.tick,
            scene.game.current_tick() as u64 + 1,
            "tick out of sequence"
        );

        for (player, command) in frame.commands {
            let Some(&team) = scene.teams.get(player) else {
                continue;
            };
            if let Some(command) = restrict(&scene.game, team, command) {
                scene
                    .game
                    .queue_next_command(command)
                    .expect("queue network command");
            }
        }
        scene.game.update();

        if scene.game.current_tick().is_multiple_of(HASH_TICKS) {
            self.send(ClientMessage::Progress {
                tick: scene.game.current_tick() as u64,
                hash: scene.game.state_hash(),
            });
        }
        true
    }

    fn send(&mut self, message: ClientMessage) {
        self.renet
            .send_message(DefaultChannel::ReliableOrdered, message.encode());
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.transport.disconnect();
    }
}

/// A full send buffer or a short network drop only loses packets, which renet
/// resends. A link that stays down ends in the netcode timeout
fn ignore_transient(result: Result<(), NetcodeTransportError>) -> Result<(), String> {
    match result {
        Err(NetcodeTransportError::IO(error))
            if matches!(
                error.kind(),
                ErrorKind::WouldBlock | ErrorKind::NetworkUnreachable | ErrorKind::HostUnreachable
            ) =>
        {
            Ok(())
        }
        result => result.map_err(|e| e.to_string()),
    }
}

/// Drops whatever a player may not command. Every peer does this on the same state.
pub(super) fn restrict(game: &Game, team: hecs::Entity, mut command: Command) -> Option<Command> {
    if game.match_finished() {
        return None;
    }
    match &mut command {
        Command::Order { units, .. }
        | Command::AttackMove { units, .. }
        | Command::AttackTarget { units, .. }
        | Command::ClearOrders { units }
        | Command::HoldPosition { units }
        | Command::Patrol { units, .. } => {
            units.retain(|&unit| {
                game.entities.satisfies::<&crate::game::Unit>(unit)
                    && game
                        .entities
                        .get::<&TeamMember>(unit)
                        .is_ok_and(|member| member.0 == team)
            });
        }
        Command::PlaceBuilding { team: target, .. }
        | Command::QueueBuildingTask { team: target, .. }
        | Command::QueueBuildingTasks { team: target, .. }
        | Command::CancelBuildingTasks { team: target, .. }
        | Command::Rally { team: target, .. }
        | Command::DeleteBuildings { team: target, .. } => {
            if *target != team {
                return None;
            }
        }
        // Debug commands are never legal in multiplayer.
        Command::SetTile { .. } | Command::SetTeamTask { .. } | Command::ClearTeamTask { .. } => {
            return None;
        }
    }
    Some(command)
}
