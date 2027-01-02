use super::determinism::hash_vec2;
use crate::sim_math::SimVec2;
use std::{
    error::Error,
    fmt,
    hash::{Hash, Hasher},
};

use crate::map::Tile;

use super::{BuildingTask, BuildingType, Game};

/// A state-changing player action scheduled for a simulation tick.
#[derive(Debug, Clone)]
pub enum Command {
    Order {
        units: Vec<hecs::Entity>,
        destination: SimVec2,
        append: bool,
    },
    AttackMove {
        units: Vec<hecs::Entity>,
        destination: SimVec2,
        append: bool,
    },
    AttackTarget {
        units: Vec<hecs::Entity>,
        target: hecs::Entity,
        append: bool,
    },
    Rally {
        team: hecs::Entity,
        buildings: Vec<hecs::Entity>,
        destination: SimVec2,
    },
    DeleteBuildings {
        team: hecs::Entity,
        buildings: Vec<hecs::Entity>,
    },
    HoldPosition {
        units: Vec<hecs::Entity>,
    },
    Patrol {
        units: Vec<hecs::Entity>,
        destination: SimVec2,
        append: bool,
    },
    CancelBuildingTasks {
        team: hecs::Entity,
        buildings: Vec<hecs::Entity>,
        count: u8,
    },
    ClearOrders {
        units: Vec<hecs::Entity>,
    },
    SetTeamTask {
        team: hecs::Entity,
        destination: SimVec2,
    },
    ClearTeamTask {
        team: hecs::Entity,
    },
    PlaceBuilding {
        team: hecs::Entity,
        center: SimVec2,
        kind: BuildingType,
    },
    QueueBuildingTask {
        team: hecs::Entity,
        building: hecs::Entity,
        task: BuildingTask,
    },
    QueueBuildingTasks {
        team: hecs::Entity,
        buildings: Vec<hecs::Entity>,
        task: BuildingTask,
        count: u8,
    },
    SetTile {
        position: SimVec2,
        tile: Tile,
    },
}

impl Command {
    fn canonicalize(&mut self) {
        if let Self::QueueBuildingTasks {
            buildings, count, ..
        }
        | Self::CancelBuildingTasks {
            buildings, count, ..
        } = self
        {
            buildings.sort_unstable();
            buildings.dedup();
            *count = (*count).min(10);
            return;
        }
        if let Self::Rally { buildings, .. } | Self::DeleteBuildings { buildings, .. } = self {
            buildings.sort_unstable();
            buildings.dedup();
            return;
        }
        let units = match self {
            Self::Order { units, .. }
            | Self::AttackMove { units, .. }
            | Self::AttackTarget { units, .. }
            | Self::ClearOrders { units }
            | Self::HoldPosition { units }
            | Self::Patrol { units, .. } => units,
            _ => return,
        };
        units.sort_unstable();
        units.dedup();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandTickError {
    pub current_tick: usize,
    pub command_tick: usize,
}

impl fmt::Display for CommandTickError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "command tick {} must be later than current tick {}",
            self.command_tick, self.current_tick
        )
    }
}

impl Error for CommandTickError {}

impl Game {
    /// Queue a command for a future tick. Commands execute in insertion order.
    pub fn queue_command(
        &mut self,
        tick: usize,
        mut command: Command,
    ) -> Result<(), CommandTickError> {
        if tick <= self.tick {
            return Err(CommandTickError {
                current_tick: self.tick,
                command_tick: tick,
            });
        }
        command.canonicalize();
        self.command_buffer
            .queued
            .entry(tick)
            .or_default()
            .push(command);
        Ok(())
    }

    /// Queue a command for the next simulation tick.
    pub fn queue_next_command(&mut self, command: Command) -> Result<(), CommandTickError> {
        self.queue_command(self.tick + 1, command)
    }

    pub fn current_tick(&self) -> usize {
        self.tick
    }

    pub(super) fn apply_commands(&mut self) {
        let Some(commands) = self.command_buffer.queued.remove(&self.tick) else {
            return;
        };
        for command in commands {
            match command {
                Command::Order {
                    units,
                    destination,
                    append,
                } => {
                    let ordinary = self.assign_worker_command(&units, destination, append);
                    self.order(ordinary, destination, append);
                }
                Command::AttackMove {
                    units,
                    destination,
                    append,
                } => self.attack_move(units, destination, append),
                Command::AttackTarget {
                    units,
                    target,
                    append,
                } => self.attack_target(units, target, append),
                Command::Rally {
                    team,
                    buildings,
                    destination,
                } => self.set_rally(team, &buildings, destination),
                Command::DeleteBuildings { team, buildings } => {
                    self.delete_buildings(team, &buildings)
                }
                Command::ClearOrders { units } => self.stop_units(units),
                Command::HoldPosition { units } => self.hold_position(units),
                Command::Patrol {
                    units,
                    destination,
                    append,
                } => self.patrol_with_append(units, destination, append),
                Command::CancelBuildingTasks {
                    team,
                    buildings,
                    count,
                } => self.cancel_building_tasks(team, &buildings, count),
                Command::SetTeamTask { team, destination } => self.set_task(destination, team),
                Command::ClearTeamTask { team } => self.unset_task(team),
                Command::SetTile { position, tile } => self.set_tile(position, tile),
                Command::QueueBuildingTasks {
                    team,
                    buildings,
                    task,
                    count,
                } => {
                    self.queue_building_tasks(team, &buildings, task, count);
                }
                Command::QueueBuildingTask {
                    team,
                    building,
                    task,
                } => {
                    self.queue_building_task(team, building, task);
                }
                Command::PlaceBuilding { team, center, kind } => {
                    self.buy_building(team, center, kind);
                }
            }
        }
    }
}

impl Command {
    pub(crate) fn code(&self) -> u8 {
        match self {
            Self::Order { .. } => 0,
            Self::ClearOrders { .. } => 1,
            Self::SetTeamTask { .. } => 2,
            Self::ClearTeamTask { .. } => 3,
            Self::SetTile { .. } => 4,
            Self::PlaceBuilding { .. } => 5,
            Self::QueueBuildingTask { .. } => 6,
            Self::QueueBuildingTasks { .. } => 7,
            Self::AttackMove { .. } => 8,
            Self::AttackTarget { .. } => 9,
            Self::Rally { .. } => 10,
            Self::DeleteBuildings { .. } => 11,
            Self::HoldPosition { .. } => 12,
            Self::Patrol { .. } => 13,
            Self::CancelBuildingTasks { .. } => 14,
        }
    }

    pub(super) fn hash_state(&self, hash: &mut impl Hasher) {
        self.code().hash(hash);
        match self {
            Self::Order {
                units,
                destination,
                append,
            } => {
                (units.len() as u64).hash(hash);
                for unit in units {
                    unit.to_bits().get().hash(hash);
                }
                hash_vec2(*destination, hash);
                append.hash(hash);
            }
            Self::AttackMove {
                units,
                destination,
                append,
            } => {
                units.len().hash(hash);
                for id in units {
                    id.to_bits().get().hash(hash);
                }
                hash_vec2(*destination, hash);
                append.hash(hash);
            }
            Self::AttackTarget {
                units,
                target,
                append,
            } => {
                units.len().hash(hash);
                for id in units {
                    id.to_bits().get().hash(hash);
                }
                target.hash(hash);
                append.hash(hash);
            }
            Self::Rally {
                team,
                buildings,
                destination,
            } => {
                team.to_bits().get().hash(hash);
                buildings.hash(hash);
                hash_vec2(*destination, hash);
            }
            Self::DeleteBuildings { team, buildings } => {
                team.to_bits().get().hash(hash);
                buildings.hash(hash);
            }
            Self::HoldPosition { units } => {
                units.hash(hash);
            }
            Self::Patrol {
                units,
                destination,
                append,
            } => {
                units.hash(hash);
                hash_vec2(*destination, hash);
                append.hash(hash);
            }
            Self::CancelBuildingTasks {
                team,
                buildings,
                count,
            } => {
                team.hash(hash);
                buildings.hash(hash);
                count.hash(hash);
            }
            Self::ClearOrders { units } => {
                (units.len() as u64).hash(hash);
                for unit in units {
                    unit.to_bits().get().hash(hash);
                }
            }
            Self::SetTeamTask { team, destination } => {
                team.to_bits().get().hash(hash);
                hash_vec2(*destination, hash);
            }
            Self::ClearTeamTask { team } => {
                team.to_bits().get().hash(hash);
            }
            Self::PlaceBuilding { team, center, kind } => {
                team.to_bits().get().hash(hash);
                hash_vec2(*center, hash);
                kind.code().hash(hash);
            }
            Self::QueueBuildingTasks {
                team,
                buildings,
                task,
                count,
            } => {
                team.to_bits().get().hash(hash);
                buildings.len().hash(hash);
                for id in buildings {
                    id.hash(hash);
                }
                task.0.hash(hash);
                count.hash(hash);
            }
            Self::QueueBuildingTask {
                team,
                building,
                task,
            } => {
                team.to_bits().get().hash(hash);
                building.hash(hash);
                task.0.hash(hash);
            }
            Self::SetTile { position, tile } => {
                hash_vec2(*position, hash);
                (*tile as u8).hash(hash);
            }
        }
    }
}

impl Command {
    /// Drops whatever a player may not command. Every peer does this on the same state.
    pub(crate) fn restrict(mut self, game: &Game, team: hecs::Entity) -> Option<Self> {
        if game.match_finished() {
            return None;
        }
        match &mut self {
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
                            .get::<&super::TeamMember>(unit)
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
            Command::SetTile { .. }
            | Command::SetTeamTask { .. }
            | Command::ClearTeamTask { .. } => {
                return None;
            }
        }
        Some(self)
    }
}
