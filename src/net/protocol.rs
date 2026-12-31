//! Wire format: little-endian, fixed-width, raw fixed-point bits

use crate::{
    example::Config,
    game::{AttackTarget, BuildingTask, BuildingType, Command},
    map::Tile,
    sim_math::{SimScalar, SimVec2},
};

/// Bump on any change to the wire format or to simulation behaviour
pub const PROTOCOL_ID: u64 = 0x5254_5354_0000_0007;

#[derive(Debug, Clone, Copy)]
pub struct Start {
    /// Also the index of the controlled team
    pub player: usize,
    pub config: Config,
    pub players: usize,
    pub seed: u64,
}

pub(super) struct Frame {
    pub tick: u64,
    pub commands: Vec<(usize, Command)>,
}

pub(super) enum ClientMessage {
    Command(Command),
    /// Sent every `HASH_TICKS` ticks; also tells the server how far this peer is
    Progress {
        tick: u64,
        hash: u64,
    },
}

pub(super) enum ServerMessage {
    Start(Start),
    Frame(Frame),
    Desync { tick: u64 },
}

impl ClientMessage {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Self::Command(command) => {
                out.push(0);
                put_command(&mut out, command);
            }
            Self::Progress { tick, hash } => {
                out.push(1);
                put_u64(&mut out, *tick);
                put_u64(&mut out, *hash);
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader(bytes);
        let message = match r.u8()? {
            0 => Self::Command(r.command()?),
            1 => Self::Progress {
                tick: r.u64()?,
                hash: r.u64()?,
            },
            _ => return None,
        };
        r.0.is_empty().then_some(message)
    }
}

impl ServerMessage {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Self::Start(start) => {
                out.push(0);
                out.push(start.player as u8);
                out.push(start.players as u8);
                put_u64(&mut out, start.seed);
                for value in [
                    start.config.width,
                    start.config.height,
                    start.config.units_per_team,
                ] {
                    out.extend(value.to_le_bytes());
                }
            }
            Self::Frame(frame) => {
                out.push(1);
                put_u64(&mut out, frame.tick);
                out.extend((frame.commands.len() as u32).to_le_bytes());
                for (player, command) in &frame.commands {
                    out.push(*player as u8);
                    put_command(&mut out, command);
                }
            }
            Self::Desync { tick } => {
                out.push(2);
                put_u64(&mut out, *tick);
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader(bytes);
        let message = match r.u8()? {
            0 => {
                let player = r.u8()? as usize;
                let players = r.u8()? as usize;
                if !(1..=crate::example::TEAM_COUNT).contains(&players) || player >= players { return None; }
                Self::Start(Start { player, players, seed:r.u64()?, config: Config {
                    width: r.i32()?, height: r.i32()?, units_per_team:r.i32()?,
                }})
            },
            1 => {
                let tick = r.u64()?;
                let count = r.u32()?;
                let commands = (0..count)
                    .map(|_| Some((r.u8()?.into(), r.command()?)))
                    .collect::<Option<_>>()?;
                Self::Frame(Frame { tick, commands })
            }
            2 => Self::Desync { tick: r.u64()? },
            _ => return None,
        };
        r.0.is_empty().then_some(message)
    }
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend(value.to_le_bytes());
}

fn put_vec2(out: &mut Vec<u8>, value: SimVec2) {
    out.extend(value.x.to_bits().to_le_bytes());
    out.extend(value.y.to_bits().to_le_bytes());
}

fn put_units(out: &mut Vec<u8>, units: &[hecs::Entity]) {
    out.extend((units.len() as u32).to_le_bytes());
    for unit in units {
        put_u64(out, unit.to_bits().get());
    }
}

fn put_buildings(out: &mut Vec<u8>, buildings: &[u32]) {
    out.extend((buildings.len() as u32).to_le_bytes());
    for id in buildings { out.extend(id.to_le_bytes()); }
}

fn put_command(out: &mut Vec<u8>, command: &Command) {
    match command {
        Command::Order {
            units,
            destination,
            append,
        } => {
            out.push(0);
            put_units(out, units);
            put_vec2(out, *destination);
            out.push(u8::from(*append));
        }
        Command::AttackMove { units, destination, append } => {
            out.push(8); put_units(out, units); put_vec2(out, *destination); out.push(u8::from(*append));
        }
        Command::AttackTarget { units, target, append } => {
            out.push(9); put_units(out, units);
            match target {
                AttackTarget::Unit(id) => { out.push(0); put_u64(out, id.to_bits().get()); }
                AttackTarget::Building(id) => { out.push(1); out.extend(id.to_le_bytes()); }
            }
            out.push(u8::from(*append));
        }
        Command::Rally { team, buildings, destination } => {
            out.push(10); put_u64(out, team.to_bits().get()); put_buildings(out, buildings); put_vec2(out, *destination);
        }
        Command::DeleteBuildings { team, buildings } => {
            out.push(11); put_u64(out, team.to_bits().get()); put_buildings(out, buildings);
        }
        Command::ClearOrders { units } => {
            out.push(1);
            put_units(out, units);
        }
        Command::SetTeamTask { team, destination } => {
            out.push(2);
            put_u64(out, team.to_bits().get());
            put_vec2(out, *destination);
        }
        Command::ClearTeamTask { team } => {
            out.push(3);
            put_u64(out, team.to_bits().get());
        }
        Command::QueueBuildingTasks { team, buildings, task, count } => {
            out.push(7);
            put_u64(out, team.to_bits().get());
            out.extend((buildings.len() as u32).to_le_bytes());
            for id in buildings { out.extend(id.to_le_bytes()); }
            out.push(*task as u8);
            out.push(*count);
        }
        Command::QueueBuildingTask { team, building, task } => {
            out.push(6);
            put_u64(out, team.to_bits().get());
            out.extend(building.to_le_bytes());
            out.push(*task as u8);
        }
        Command::PlaceBuilding { team, center, kind } => {
            out.push(5);
            put_u64(out, team.to_bits().get());
            put_vec2(out, *center);
            out.push(match kind {
                BuildingType::Warehouse => 0,
                BuildingType::Producer => 1,
                BuildingType::Headquarters => 2,
            });
        }
        Command::SetTile { position, tile } => {
            out.push(4);
            put_vec2(out, *position);
            out.push(match tile {
                Tile::Open => 0,
                Tile::Wall => 1,
            });
        }
    }
}

/// Every read is checked: the bytes come from another machine
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, tail) = self.0.split_first_chunk::<N>()?;
        self.0 = tail;
        Some(*head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.array().map(u8::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn i32(&mut self) -> Option<i32> {
        self.array().map(i32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    /// Rejects positions the simulation would panic on
    fn vec2(&mut self) -> Option<SimVec2> {
        let x = SimScalar::from_bits(i64::from_le_bytes(self.array()?));
        let y = SimScalar::from_bits(i64::from_le_bytes(self.array()?));
        let value = SimVec2::new(x, y);
        value.in_world_range().then_some(value)
    }

    fn entity(&mut self) -> Option<hecs::Entity> {
        hecs::Entity::from_bits(self.u64()?)
    }

    fn units(&mut self) -> Option<Vec<hecs::Entity>> {
        let count = self.u32()?;
        (0..count).map(|_| self.entity()).collect()
    }

    fn buildings(&mut self) -> Option<Vec<u32>> {
        let n = self.u32()? as usize;
        if n > self.0.len() / 4 { return None; }
        (0..n).map(|_| self.u32()).collect()
    }

    fn command(&mut self) -> Option<Command> {
        Some(match self.u8()? {
            0 => Command::Order {
                units: self.units()?,
                destination: self.vec2()?,
                append: self.u8()? != 0,
            },
            8 => Command::AttackMove { units: self.units()?, destination: self.vec2()?, append: self.u8()? != 0 },
            9 => Command::AttackTarget {
                units: self.units()?,
                target: match self.u8()? { 0 => AttackTarget::Unit(self.entity()?), 1 => AttackTarget::Building(self.u32()?), _ => return None },
                append: self.u8()? != 0,
            },
            10 => Command::Rally { team: self.entity()?, buildings: self.buildings()?, destination: self.vec2()? },
            11 => Command::DeleteBuildings { team: self.entity()?, buildings: self.buildings()? },
            1 => Command::ClearOrders {
                units: self.units()?,
            },
            2 => Command::SetTeamTask {
                team: self.entity()?,
                destination: self.vec2()?,
            },
            3 => Command::ClearTeamTask {
                team: self.entity()?,
            },
            7 => {
                let team = self.entity()?;
                let len = self.u32()? as usize;
                if len > self.0.len() / 4 { return None; }
                let buildings = (0..len).map(|_| self.u32()).collect::<Option<Vec<_>>>()?;
                let task = match self.u8()? { 0 => BuildingTask::MakeUnit, 1 => BuildingTask::MakeCannon, 2 => BuildingTask::MakeWorker, 3 => BuildingTask::UpgradeSpeed, 4 => BuildingTask::UnlockCannon, _ => return None };
                let count = self.u8()?;
                if !(1..=10).contains(&count) { return None; }
                Command::QueueBuildingTasks { team, buildings, task, count }
            }
            6 => Command::QueueBuildingTask {
                team: self.entity()?,
                building: self.u32()?,
                task: match self.u8()? { 0 => BuildingTask::MakeUnit, 1 => BuildingTask::MakeCannon, 2 => BuildingTask::MakeWorker, 3 => BuildingTask::UpgradeSpeed, 4 => BuildingTask::UnlockCannon, _ => return None },
            },
            5 => Command::PlaceBuilding {
                team: self.entity()?,
                center: self.vec2()?,
                kind: match self.u8()? {
                    0 => BuildingType::Warehouse,
                    1 => BuildingType::Producer,
                    2 => BuildingType::Headquarters,
                    _ => return None,
                },
            },
            4 => Command::SetTile {
                position: self.vec2()?,
                tile: match self.u8()? {
                    0 => Tile::Open,
                    1 => Tile::Wall,
                    _ => return None,
                },
            },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_commands_round_trip_and_reject_unknown_types() {
        let team = hecs::World::new().spawn(());
        let message = ClientMessage::Command(Command::QueueBuildingTask {
            team, building: 42, task: BuildingTask::MakeUnit,
        });
        let mut bytes = message.encode();
        assert!(matches!(ClientMessage::decode(&bytes),
            Some(ClientMessage::Command(Command::QueueBuildingTask { team: t, building: 42, task: BuildingTask::MakeUnit }))
                if t == team));
        *bytes.last_mut().unwrap() = 255;
        assert!(ClientMessage::decode(&bytes).is_none());
    }

    #[test]
    fn economy_task_tags_round_trip() {
        let team = hecs::World::new().spawn(());
        for task in [BuildingTask::MakeWorker, BuildingTask::UpgradeSpeed, BuildingTask::UnlockCannon] {
            let cmd = Command::QueueBuildingTasks { team, buildings: vec![1], task, count: 1 };
            let bytes = ClientMessage::Command(cmd).encode();
            assert!(matches!(ClientMessage::decode(&bytes), Some(ClientMessage::Command(Command::QueueBuildingTasks { task: got, .. })) if got == task));
        }
    }

    #[test]
    fn batch_task_round_trip_rejects_invalid_count() {
        let team = hecs::World::new().spawn(());
        let message = ClientMessage::Command(Command::QueueBuildingTasks {
            team, buildings: vec![4, 9], task: BuildingTask::MakeUnit, count: 10,
        });
        let mut bytes = message.encode();
        assert!(matches!(ClientMessage::decode(&bytes),
            Some(ClientMessage::Command(Command::QueueBuildingTasks { team: t, buildings, task: BuildingTask::MakeUnit, count: 10 }))
                if t == team && buildings == vec![4, 9]));
        for invalid in [0, 11] {
            *bytes.last_mut().unwrap() = invalid;
            assert!(ClientMessage::decode(&bytes).is_none());
        }
    }

    #[test]
    fn building_commands_round_trip_and_reject_unknown_types() {
        let team = hecs::World::new().spawn(());
        let center = SimVec2::from_ints(64, 80);
        for kind in [BuildingType::Warehouse, BuildingType::Producer] {
            let message = ClientMessage::Command(Command::PlaceBuilding { team, center, kind });
            let mut bytes = message.encode();
            assert!(matches!(ClientMessage::decode(&bytes),
                Some(ClientMessage::Command(Command::PlaceBuilding { team: t, center: c, kind: k }))
                    if t == team && c == center && k == kind));
            *bytes.last_mut().unwrap() = 255;
            assert!(ClientMessage::decode(&bytes).is_none());
        }
    }
}

#[cfg(test)]
mod gameplay3_tests {
    use super::*;
    #[test]
    fn new_commands_and_seeded_start_round_trip() {
        let team = hecs::World::new().spawn(());
        let destination = SimVec2::from_ints(100, 200);
        let commands = [
            Command::AttackMove { units:vec![team], destination, append:true },
            Command::AttackTarget { units:vec![team], target:AttackTarget::Unit(team), append:false },
            Command::AttackTarget { units:vec![team], target:AttackTarget::Building(12), append:true },
            Command::Rally { team, buildings:vec![12,13], destination },
            Command::DeleteBuildings { team, buildings:vec![14] },
            Command::QueueBuildingTasks { team, buildings:vec![2], task:BuildingTask::MakeCannon, count:10 },
        ];
        for command in commands {
            let bytes = ClientMessage::Command(command).encode();
            assert_eq!(ClientMessage::decode(&bytes).unwrap().encode(), bytes);
        }
        let bytes = ServerMessage::Start(Start { player:1, players:2, seed:42, config:Config::default() }).encode();
        let Some(ServerMessage::Start(start)) = ServerMessage::decode(&bytes) else { panic!("missing start") };
        assert_eq!((start.player, start.players, start.seed), (1,2,42));
    }
}
