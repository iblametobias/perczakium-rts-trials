use std::collections::BTreeSet;

use macroquad::math::Vec2;

use crate::map::TILE_SIZE;

use super::{Collider, Game, Position, Tasks, TeamMember};

/// A unit has arrived within this times the square root of the group size
const ARRIVAL_PACKING: f32 = 2.5;

pub type OrderId = u64;

/// A destination shared by every unit it was given to
pub(super) struct Order {
    pub(super) destination:    Vec2,
    pub(super) arrival_radius: f32,
    pub(super) _attack:        bool,
}

impl Game {
    /// Sends units to `destination`, after their current tasks if `append`
    pub fn order(&mut self, units: impl IntoIterator<Item = hecs::Entity>, destination: Vec2, append: bool) {
        let units: BTreeSet<_> = units.into_iter()
            .filter(|&unit| self.entities.satisfies::<&Tasks>(unit))
            .collect();

        if units.is_empty() { return; }

        let id = self.next_order;
        self.next_order += 1;

        let arrival_radius = (ARRIVAL_PACKING * (units.len() as f32).sqrt()).max(TILE_SIZE);
        self.orders.insert(id, Order { destination, arrival_radius, _attack: false });
        self.pending.push_back(id);

        for unit in units {
            let tasks = self.entities.query_one_mut::<&mut Tasks>(unit).unwrap();
            if !append { tasks.queue.clear(); }
            tasks.queue.push_back(id);
        }
    }

    /// Stops units and forgets everything queued for them
    pub fn clear_orders(&mut self, units: impl IntoIterator<Item = hecs::Entity>) {
        for unit in units {
            if let Ok(tasks) = self.entities.query_one_mut::<&mut Tasks>(unit) {
                *tasks = Tasks::default();
            }
        }
    }

    pub fn set_task(&mut self, destination: Vec2, team: hecs::Entity) {
        let units = self.team_units(team);
        self.order(units, destination, false);
    }

    pub fn unset_task(&mut self, team: hecs::Entity) {
        let units = self.team_units(team);
        self.clear_orders(units);
    }

    pub fn team_units(&mut self, team: hecs::Entity) -> Vec<hecs::Entity> {
        self.entities.query_mut::<(hecs::Entity, &TeamMember)>()
            .into_iter()
            .filter(|(_, member)| member.0 == team)
            .map(|(unit, _)| unit)
            .collect()
    }

    /// The team's unit closest to `position`, no further than its radius or `reach`
    pub fn unit_at(&mut self, team: hecs::Entity, position: Vec2, reach: f32) -> Option<hecs::Entity> {
        self.entities.query_mut::<(hecs::Entity, &Position, &Collider, &TeamMember)>()
            .into_iter()
            .filter(|(.., member)| member.0 == team)
            .map(|(unit, pos, col, _)| (unit, pos.0.distance_squared(position), col.radius.max(reach)))
            .filter(|&(_, distance, reach)| distance <= reach * reach)
            .min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
            .map(|(unit, ..)| unit)
    }

    /// The team's units inside the box spanned by two corners
    pub fn units_in(&mut self, team: hecs::Entity, a: Vec2, b: Vec2) -> Vec<hecs::Entity> {
        let (min, max) = (a.min(b), a.max(b));

        self.entities.query_mut::<(hecs::Entity, &Position, &TeamMember)>()
            .into_iter()
            .filter(|(_, pos, member)| member.0 == team && pos.0.cmpge(min).all() && pos.0.cmple(max).all())
            .map(|(unit, ..)| unit)
            .collect()
    }

    /// Drops orders no unit refers to, and returns the ones being carried out
    pub(super) fn sweep_orders(&mut self) -> Vec<OrderId> {
        let mut used = BTreeSet::new();
        let mut active = BTreeSet::new();

        for tasks in self.entities.query_mut::<&Tasks>() {
            used.extend(tasks.following);
            used.extend(tasks.queue.iter().copied());
            active.extend(tasks.queue.front().copied());
        }

        self.orders.retain(|id, _| used.contains(id));
        self.flows.retain(|id, _| used.contains(id));
        self.pending.retain(|id| used.contains(id));

        active.into_iter().collect()
    }

    /// Moves units on to newly built fields, and to their next task once they arrive
    pub(super) fn advance_tasks(&mut self) {
        let (flows, orders, map) = (&self.flows, &self.orders, &self.map);

        for (pos, tasks) in self.entities.query_mut::<(&Position, &mut Tasks)>() {
            let Some(&current) = tasks.queue.front() else { continue };
            let Some(flow) = flows.get(&current) else { continue };
            tasks.following = Some(current);

            let Some(&next) = tasks.queue.get(1) else { continue };

            if flows.contains_key(&next) && flow.reached(map, pos.0, orders[&current].arrival_radius) {
                tasks.queue.pop_front();
                tasks.following = Some(next);
            }
        }
    }
}
