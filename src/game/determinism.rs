use crate::sim_math::SimVec2;
use std::hash::{Hash, Hasher};

use super::{
    Collider, Game, Mass, Position, PreviousPosition, Resistance, Tasks, TeamMember, Thrust, Unit,
    Velocity,
};

/// FNV-1a diagnostic hash. This is not a cryptographic integrity check.
#[derive(Clone)]
pub(super) struct StateHasher(u64);

impl Default for StateHasher {
    fn default() -> Self {
        Self(0xcbf29ce484222325)
    }
}

impl Hasher for StateHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
    fn write_u8(&mut self, value: u8) {
        self.write(&value.to_le_bytes());
    }
    fn write_i8(&mut self, value: i8) {
        self.write(&value.to_le_bytes());
    }
    fn write_u16(&mut self, value: u16) {
        self.write(&value.to_le_bytes());
    }
    fn write_i16(&mut self, value: i16) {
        self.write(&value.to_le_bytes());
    }
    fn write_u32(&mut self, value: u32) {
        self.write(&value.to_le_bytes());
    }
    fn write_i32(&mut self, value: i32) {
        self.write(&value.to_le_bytes());
    }
    fn write_u64(&mut self, value: u64) {
        self.write(&value.to_le_bytes());
    }
    fn write_i64(&mut self, value: i64) {
        self.write(&value.to_le_bytes());
    }
    fn write_u128(&mut self, value: u128) {
        self.write(&value.to_le_bytes());
    }
    fn write_i128(&mut self, value: i128) {
        self.write(&value.to_le_bytes());
    }
    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }
    fn write_isize(&mut self, value: isize) {
        self.write_i64(value as i64);
    }
}

pub(super) fn hash_vec2(value: SimVec2, hash: &mut impl Hasher) {
    value.x.to_bits().hash(hash);
    value.y.to_bits().hash(hash);
}

impl Game {
    /// Hash the logical state at the end of the current tick.
    /// Excludes rendering, profiling, and asynchronous worker readiness.
    /// Encodes primitive integers in little-endian, with usize always u64.
    pub fn state_hash(&self) -> u64 {
        let mut hash = StateHasher::default();
        self.tick.hash(&mut hash);
        super::stats().fingerprint.hash(&mut hash);
        hash_vec2(self.map_border, &mut hash);
        self.map.hash_state(&mut hash);
        self.navigation.map_dirty.hash(&mut hash);
        self.economy_state.deposits.len().hash(&mut hash);
        self.economy_state.initial_ore.hash(&mut hash);
        for d in &self.economy_state.deposits {
            hash_vec2(d.position, &mut hash);
            d.remaining.hash(&mut hash);
            d.kind.hash(&mut hash);
            d.access.is_some().hash(&mut hash);
            if let Some(p) = d.access {
                hash_vec2(p, &mut hash);
            }
        }

        let mut teams: Vec<_> = self
            .entities
            .query::<(hecs::Entity, &super::Team)>()
            .iter()
            .map(|(id, _)| id)
            .collect();
        teams.sort_unstable();
        (teams.len() as u64).hash(&mut hash);
        for id in teams {
            id.to_bits().get().hash(&mut hash);
            self.resources(id).hash(&mut hash);
            self.ore(id).hash(&mut hash);
            if let Ok(u) = self.entities.get::<&super::Upgrades>(id) {
                u.speed.hash(&mut hash);
                u.cannon.hash(&mut hash);
                u.technologies.hash(&mut hash);
            }
            self.entities
                .satisfies::<&super::Participant>(id)
                .hash(&mut hash);
            self.entities
                .satisfies::<&super::Eliminated>(id)
                .hash(&mut hash);
        }

        let mut entities: Vec<_> = self
            .entities
            .query::<(hecs::Entity, &Unit)>()
            .iter()
            .map(|(entity, _)| entity)
            .collect();
        entities.sort_unstable();
        (entities.len() as u64).hash(&mut hash);
        for entity in entities {
            entity.to_bits().get().hash(&mut hash);
            let p = self
                .entities
                .get::<&Position>(entity)
                .expect("unit position");
            let previous = self
                .entities
                .get::<&PreviousPosition>(entity)
                .expect("unit previous position");
            let velocity = self
                .entities
                .get::<&Velocity>(entity)
                .expect("unit velocity");
            let mass = self.entities.get::<&Mass>(entity).expect("unit mass");
            let collider = self
                .entities
                .get::<&Collider>(entity)
                .expect("unit collider");
            let thrust = self.entities.get::<&Thrust>(entity).expect("unit thrust");
            let resistance = self
                .entities
                .get::<&Resistance>(entity)
                .expect("unit resistance");
            let tasks = self.entities.get::<&Tasks>(entity).expect("unit tasks");
            super::combat::hash_unit(
                self.entities.get::<&super::Health>(entity).ok().as_deref(),
                self.entities.get::<&super::Weapons>(entity).ok().as_deref(),
                &mut hash,
            );
            if let Ok(r) = self.entities.get::<&super::Rotation>(entity) {
                hash_vec2(r.forward, &mut hash);
                r.aim.is_some().hash(&mut hash);
                if let Some(a) = r.aim {
                    hash_vec2(a, &mut hash);
                }
            }
            let worker = self.entities.get::<&super::Worker>(entity).ok();
            worker.is_some().hash(&mut hash);
            if let Some(w) = worker {
                w.hash_state(&mut hash);
                tasks.economy.hash(&mut hash);
            }
            hash_vec2(p.0, &mut hash);
            hash_vec2(previous.0, &mut hash);
            hash_vec2(velocity.0, &mut hash);
            mass.0.to_bits().hash(&mut hash);
            collider.radius.to_bits().hash(&mut hash);
            thrust.0.to_bits().hash(&mut hash);
            resistance.0.to_bits().hash(&mut hash);
            (self.unit_kind(entity).0).hash(&mut hash);
            self.entities
                .get::<&super::VisionRange>(entity)
                .expect("unit vision")
                .0
                .to_bits()
                .hash(&mut hash);
            tasks.engaged.hash(&mut hash);
            tasks.combat_target.hash(&mut hash);
            tasks.pursuit.is_some().hash(&mut hash);
            if let Some(dir) = tasks.pursuit {
                hash_vec2(dir, &mut hash);
            }
            tasks.patrol.hash(&mut hash);
            tasks.hold.is_some().hash(&mut hash);
            if let Some(p) = tasks.hold {
                hash_vec2(p, &mut hash);
            }
            match tasks.following {
                Some(id) => {
                    1u8.hash(&mut hash);
                    id.hash(&mut hash);
                }
                None => 0u8.hash(&mut hash),
            }
            (tasks.queue.len() as u64).hash(&mut hash);
            for id in &tasks.queue {
                id.hash(&mut hash);
            }
            match tasks.post {
                Some(post) => {
                    1u8.hash(&mut hash);
                    post.order.hash(&mut hash);
                    hash_vec2(post.position, &mut hash);
                    (post.phase as u8).hash(&mut hash);
                }
                None => 0u8.hash(&mut hash),
            }
            match self.entities.get::<&TeamMember>(entity) {
                Ok(team) => {
                    1u8.hash(&mut hash);
                    team.0.to_bits().get().hash(&mut hash);
                }
                Err(_) => 0u8.hash(&mut hash),
            }
        }

        (self.combat_state.projectiles.len() as u64).hash(&mut hash);
        for projectile in &self.combat_state.projectiles {
            projectile.hash_state(&mut hash);
        }

        self.building_unit_cap.hash(&mut hash);
        self.hash_buildings(&mut hash);
        self.navigation.next_order.hash(&mut hash);
        (self.navigation.orders.len() as u64).hash(&mut hash);
        for (&id, order) in &self.navigation.orders {
            id.hash(&mut hash);
            hash_vec2(order.destination, &mut hash);
            order.arrival_radius.to_bits().hash(&mut hash);
            order._attack.hash(&mut hash);
            order.target.hash(&mut hash);
            hash_vec2(order.forward, &mut hash);
            hash_vec2(order.anchor, &mut hash);
            order.seek_radius.to_bits().hash(&mut hash);
            order.pace.to_bits().hash(&mut hash);
            order.clearance.to_bits().hash(&mut hash);
        }
        self.navigation.repath_cursor.hash(&mut hash);
        (self.navigation.pending.len() as u64).hash(&mut hash);
        for id in &self.navigation.pending {
            id.hash(&mut hash);
        }

        let mut flow_ids: Vec<_> = self.navigation.flows.keys().copied().collect();
        flow_ids.sort_unstable();
        (flow_ids.len() as u64).hash(&mut hash);
        for id in flow_ids {
            id.hash(&mut hash);
            self.navigation.flows[&id].hash_state(&mut hash);
        }
        self.navigation.economic.hash_state(&mut hash);
        if let Some(batch) = &self.navigation.batch {
            1u8.hash(&mut hash);
            batch.apply_tick.hash(&mut hash);
            batch.input_hash.hash(&mut hash);
        } else {
            0u8.hash(&mut hash);
        }

        (self.command_buffer.queued.len() as u64).hash(&mut hash);
        for (&tick, commands) in &self.command_buffer.queued {
            tick.hash(&mut hash);
            (commands.len() as u64).hash(&mut hash);
            for command in commands {
                command.hash_state(&mut hash);
            }
        }
        hash.finish()
    }
}

impl super::Command {
    pub(super) fn hash_state(&self, hash: &mut impl Hasher) {
        match self {
            Self::Order {
                units,
                destination,
                append,
            } => {
                0u8.hash(hash);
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
                8u8.hash(hash);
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
                9u8.hash(hash);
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
                10u8.hash(hash);
                team.to_bits().get().hash(hash);
                buildings.hash(hash);
                hash_vec2(*destination, hash);
            }
            Self::DeleteBuildings { team, buildings } => {
                11u8.hash(hash);
                team.to_bits().get().hash(hash);
                buildings.hash(hash);
            }
            Self::HoldPosition { units } => {
                12u8.hash(hash);
                units.hash(hash);
            }
            Self::Patrol { units, destination } => {
                13u8.hash(hash);
                units.hash(hash);
                hash_vec2(*destination, hash);
            }
            Self::CancelBuildingTasks {
                team,
                buildings,
                count,
            } => {
                14u8.hash(hash);
                team.hash(hash);
                buildings.hash(hash);
                count.hash(hash);
            }
            Self::ClearOrders { units } => {
                1u8.hash(hash);
                (units.len() as u64).hash(hash);
                for unit in units {
                    unit.to_bits().get().hash(hash);
                }
            }
            Self::SetTeamTask { team, destination } => {
                2u8.hash(hash);
                team.to_bits().get().hash(hash);
                hash_vec2(*destination, hash);
            }
            Self::ClearTeamTask { team } => {
                3u8.hash(hash);
                team.to_bits().get().hash(hash);
            }
            Self::PlaceBuilding { team, center, kind } => {
                5u8.hash(hash);
                team.to_bits().get().hash(hash);
                hash_vec2(*center, hash);
                match kind {
                    super::BuildingType::Warehouse => 0u8.hash(hash),
                    super::BuildingType::Producer => 1u8.hash(hash),
                    super::BuildingType::Headquarters => 2u8.hash(hash),
                    super::BuildingType::Tower => 3u8.hash(hash),
                }
            }
            Self::QueueBuildingTasks {
                team,
                buildings,
                task,
                count,
            } => {
                7u8.hash(hash);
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
                6u8.hash(hash);
                team.to_bits().get().hash(hash);
                building.hash(hash);
                task.0.hash(hash);
            }
            Self::SetTile { position, tile } => {
                4u8.hash(hash);
                hash_vec2(*position, hash);
                (*tile as u8).hash(hash);
            }
        }
    }
}
