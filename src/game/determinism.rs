use std::hash::{Hash, Hasher};

use super::{Collider, Game, Mass, Position, PreviousPosition, Resistance, Tasks, TeamMember, Thrust, Unit, Velocity};
use crate::map::Tile;

/// FNV-1a diagnostic hash. This is not a cryptographic integrity check.
#[derive(Clone)]
pub(super) struct StateHasher(u64);

impl Default for StateHasher {
    fn default() -> Self { Self(0xcbf29ce484222325) }
}

impl Hasher for StateHasher {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
}

pub(super) fn hash_vec2(value: macroquad::math::Vec2, hash: &mut impl Hasher) {
    value.x.to_bits().hash(hash);
    value.y.to_bits().hash(hash);
}

impl Game {
    /// Hash the logical state at the end of the current tick.
    /// Excludes rendering, profiling, and asynchronous worker readiness.
    /// Floating-point equality is scoped to the same executable and platform.
    pub fn state_hash(&self) -> u64 {
        let mut hash = StateHasher::default();
        self.tick.hash(&mut hash);
        hash_vec2(self.map_border, &mut hash);
        self.map.hash_state(&mut hash);
        self.map_dirty.hash(&mut hash);

        let mut entities: Vec<_> = self.entities.query::<(hecs::Entity, &Unit)>()
            .iter().map(|(entity, _)| entity).collect();
        entities.sort_unstable();
        (entities.len() as u64).hash(&mut hash);
        for entity in entities {
            entity.hash(&mut hash);
            let p = self.entities.get::<&Position>(entity).expect("unit position");
            let previous = self.entities.get::<&PreviousPosition>(entity).expect("unit previous position");
            let velocity = self.entities.get::<&Velocity>(entity).expect("unit velocity");
            let mass = self.entities.get::<&Mass>(entity).expect("unit mass");
            let collider = self.entities.get::<&Collider>(entity).expect("unit collider");
            let thrust = self.entities.get::<&Thrust>(entity).expect("unit thrust");
            let resistance = self.entities.get::<&Resistance>(entity).expect("unit resistance");
            let tasks = self.entities.get::<&Tasks>(entity).expect("unit tasks");
            hash_vec2(p.0, &mut hash);
            hash_vec2(previous.0, &mut hash);
            hash_vec2(velocity.0, &mut hash);
            mass.0.to_bits().hash(&mut hash);
            collider.radius.to_bits().hash(&mut hash);
            thrust.0.to_bits().hash(&mut hash);
            resistance.0.to_bits().hash(&mut hash);
            tasks.following.hash(&mut hash);
            (tasks.queue.len() as u64).hash(&mut hash);
            for id in &tasks.queue { id.hash(&mut hash); }
            match self.entities.get::<&TeamMember>(entity) {
                Ok(team) => { 1u8.hash(&mut hash); team.0.hash(&mut hash); }
                Err(_) => 0u8.hash(&mut hash),
            }
        }

        self.next_order.hash(&mut hash);
        (self.orders.len() as u64).hash(&mut hash);
        for (&id, order) in &self.orders {
            id.hash(&mut hash);
            hash_vec2(order.destination, &mut hash);
            order.arrival_radius.to_bits().hash(&mut hash);
            order._attack.hash(&mut hash);
        }
        self.repath_cursor.hash(&mut hash);
        (self.pending.len() as u64).hash(&mut hash);
        for id in &self.pending { id.hash(&mut hash); }

        let mut flow_ids: Vec<_> = self.flows.keys().copied().collect();
        flow_ids.sort_unstable();
        (flow_ids.len() as u64).hash(&mut hash);
        for id in flow_ids {
            id.hash(&mut hash);
            self.flows[&id].hash_state(&mut hash);
        }
        if let Some(batch) = &self.batch {
            1u8.hash(&mut hash);
            batch.apply_tick.hash(&mut hash);
            batch.input_hash.hash(&mut hash);
        } else { 0u8.hash(&mut hash); }

        (self.commands.len() as u64).hash(&mut hash);
        for (&tick, commands) in &self.commands {
            tick.hash(&mut hash);
            (commands.len() as u64).hash(&mut hash);
            for command in commands { command.hash_state(&mut hash); }
        }
        hash.finish()
    }
}

impl super::Command {
    pub(super) fn hash_state(&self, hash: &mut impl Hasher) {
        match self {
            Self::Order { units, destination, append } => {
                0u8.hash(hash); units.hash(hash); hash_vec2(*destination, hash); append.hash(hash);
            }
            Self::ClearOrders { units } => { 1u8.hash(hash); units.hash(hash); }
            Self::SetTeamTask { team, destination } => {
                2u8.hash(hash); team.hash(hash); hash_vec2(*destination, hash);
            }
            Self::ClearTeamTask { team } => { 3u8.hash(hash); team.hash(hash); }
            Self::SetTile { position, tile } => {
                4u8.hash(hash); hash_vec2(*position, hash);
                match tile { Tile::Open => 0u8.hash(hash), Tile::Wall => 1u8.hash(hash) }
            }
        }
    }
}
