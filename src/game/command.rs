use crate::sim_math::SimVec2;
use std::{error::Error, fmt};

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
                    let ordinary = self.assign_worker_command(&units, destination);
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
                Command::ClearOrders { units } => self.clear_orders(units),
                Command::HoldPosition { units } => self.hold_position(units),
                Command::Patrol { units, destination } => self.patrol(units, destination),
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
