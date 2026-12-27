use crate::{s, sim_math::*};
use std::collections::BTreeSet;

use crate::map::TILE_SIZE;

use super::{
    Collider, Game, Position, Tasks, TeamMember, formation,
    units::{Post, PostPhase},
};

/// A unit has arrived within this times the square root of the group size
const ARRIVAL_PACKING: SimScalar = s!(2.5);

pub type OrderId = u64;

/// A destination shared by every unit it was given to
pub(super) struct Order {
    pub(super) destination: SimVec2,
    pub(super) arrival_radius: SimScalar,
    pub(super) _attack: bool,
    /// The direction the formation faces
    pub(super) forward: SimVec2,
    /// The formation is built around this point
    pub(super) anchor: SimVec2,
    /// Units this close to the anchor may head straight for their posts
    pub(super) seek_radius: SimScalar,
}

impl Game {
    /// Sends units to `destination`, after their current tasks if `append`
    pub fn order(
        &mut self,
        units: impl IntoIterator<Item = hecs::Entity>,
        destination: SimVec2,
        append: bool,
    ) {
        assert!(
            destination.in_world_range(),
            "order outside supported world range"
        );
        let units: BTreeSet<_> = units
            .into_iter()
            .filter(|&unit| {
                self.entities
                    .satisfies::<(&Tasks, &Position, &Collider)>(unit)
            })
            .collect();

        if units.is_empty() {
            return;
        }

        let id = self.next_order;
        self.next_order += 1;

        let arrival_radius = (ARRIVAL_PACKING
            .strict_mul(sqrt(SimScalar::strict_from_num(units.len()))))
        .max(TILE_SIZE);

        // face the way the group as a whole is going
        let (mut x, mut y) = (0i64, 0i64);
        for &unit in &units {
            let pos = self.entities.query_one_mut::<&Position>(unit).unwrap().0;
            x += pos.x.to_bits();
            y += pos.y.to_bits();
        }
        let count = units.len() as i64;
        let centroid = vec2(
            SimScalar::from_bits(x / count),
            SimScalar::from_bits(y / count),
        );
        let mut forward = (destination - centroid).normalize_or_zero();
        if forward == SimVec2::ZERO {
            forward = SimVec2::X;
        }

        self.orders.insert(
            id,
            Order {
                destination,
                arrival_radius,
                _attack: false,
                forward,
                anchor: destination,
                seek_radius: arrival_radius,
            },
        );
        self.pending.push_back(id);

        for unit in units {
            let tasks = self.entities.query_one_mut::<&mut Tasks>(unit).unwrap();
            if !append {
                tasks.queue.clear();
            }
            tasks.queue.push_back(id);
            tasks.post = None;
        }
        self.form_up(id);
    }

    /// Gives a post to every unit whose last order is `id`
    fn form_up(&mut self, id: OrderId) {
        let mut units = Vec::new();
        let mut radius = s!(0);
        for (unit, pos, col, tasks) in self
            .entities
            .query_mut::<(hecs::Entity, &Position, &Collider, &mut Tasks)>()
        {
            if tasks.queue.back() == Some(&id) {
                tasks.post = None;
                radius = radius.max(col.radius);
                units.push((unit, pos.0));
            }
        }
        if units.is_empty() {
            return;
        }

        let order = self.orders.get_mut(&id).expect("queued order");
        let anchor = formation::anchor(&self.map, self.map_border, order.destination, radius);
        let ranks = formation::ranks(
            &self.map,
            self.map_border,
            anchor,
            order.forward,
            radius,
            units.len(),
        );

        // every post has to be within reach of the switch to seeking it
        let furthest = ranks
            .iter()
            .flatten()
            .map(|&p| p.distance(anchor))
            .max()
            .unwrap_or_default();
        order.anchor = anchor;
        order.seek_radius = order
            .arrival_radius
            .max(furthest + formation::spacing(radius) * s!(2));

        for (unit, position) in formation::assign(&ranks, units, order.forward) {
            let tasks = self.entities.query_one_mut::<&mut Tasks>(unit).unwrap();
            tasks.post = Some(Post {
                order: id,
                position,
                phase: PostPhase::Travel,
            });
        }
    }

    /// Forms orders up again if a wall now covers or hides one of their posts
    pub(super) fn reform_blocked(&mut self) {
        let mut blocked = BTreeSet::new();
        for (col, tasks) in self.entities.query_mut::<(&Collider, &Tasks)>() {
            let Some(post) = tasks.post else {
                continue;
            };
            // swept orders cannot leave posts behind, but don't rely on it
            let Some(order) = self.orders.get(&post.order) else {
                continue;
            };
            if !formation::is_valid_slot(
                &self.map,
                self.map_border,
                order.anchor,
                post.position,
                col.radius,
            ) {
                blocked.insert(post.order);
            }
        }

        for id in blocked {
            self.form_up(id);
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

    pub fn set_task(&mut self, destination: SimVec2, team: hecs::Entity) {
        let units = self.team_units(team);
        self.order(units, destination, false);
    }

    pub fn unset_task(&mut self, team: hecs::Entity) {
        let units = self.team_units(team);
        self.clear_orders(units);
    }

    pub fn team_units(&mut self, team: hecs::Entity) -> Vec<hecs::Entity> {
        self.entities
            .query_mut::<(hecs::Entity, &TeamMember)>()
            .into_iter()
            .filter(|(_, member)| member.0 == team)
            .map(|(unit, _)| unit)
            .collect()
    }

    /// The team's unit closest to `position`, no further than its radius or `reach`
    pub fn unit_at(
        &mut self,
        team: hecs::Entity,
        position: SimVec2,
        reach: SimScalar,
    ) -> Option<hecs::Entity> {
        self.entities
            .query_mut::<(hecs::Entity, &Position, &Collider, &TeamMember)>()
            .into_iter()
            .filter(|(.., member)| member.0 == team)
            .map(|(unit, pos, col, _)| {
                (
                    unit,
                    pos.0.distance_squared(position),
                    col.radius.max(reach),
                )
            })
            .filter(|&(_, distance, reach)| distance <= reach.strict_mul(reach))
            .min_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
            .map(|(unit, ..)| unit)
    }

    /// The team's units inside the box spanned by two corners
    pub fn units_in(&mut self, team: hecs::Entity, a: SimVec2, b: SimVec2) -> Vec<hecs::Entity> {
        let (min, max) = (a.min(b), a.max(b));

        self.entities
            .query_mut::<(hecs::Entity, &Position, &TeamMember)>()
            .into_iter()
            .filter(|(_, pos, member)| {
                member.0 == team
                    && pos.0.x >= min.x
                    && pos.0.y >= min.y
                    && pos.0.x <= max.x
                    && pos.0.y <= max.y
            })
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
            let Some(&current) = tasks.queue.front() else {
                continue;
            };
            let Some(flow) = flows.get(&current) else {
                continue;
            };
            tasks.following = Some(current);

            let Some(&next) = tasks.queue.get(1) else {
                continue;
            };

            if flows.contains_key(&next)
                && flow.reached(map, pos.0, orders[&current].arrival_radius)
            {
                tasks.queue.pop_front();
                tasks.following = Some(next);
            }
        }
    }
}
