use crate::{s, sim_math::*};
use std::collections::{BTreeMap, BTreeSet};

use crate::map::TILE_SIZE;

use super::{
    Collider, Game, Position, Tasks, TeamMember, formation,
    units::{Post, PostPhase},
};

/// A unit has arrived within this times the square root of the group size
const ARRIVAL_PACKING: SimScalar = s!(2.5);

/// Ticks between looking for posts worth trading
pub(super) const RESORT_TICKS: usize = 10;
/// A trade has to save this much squared distance, so near ties don't flap
const RESORT_MIN_GAIN: SimScalar = s!(20.0);

pub type OrderId = u64;

/// A destination shared by every unit it was given to
pub(super) struct Order {
    pub(super) destination: SimVec2,
    pub(super) arrival_radius: SimScalar,
    pub(super) _attack: bool,
    pub(super) target: Option<hecs::Entity>,
    /// The direction the formation faces
    pub(super) forward: SimVec2,
    /// The formation is built around this point
    pub(super) anchor: SimVec2,
    /// Units this close to the anchor may head straight for their posts
    pub(super) seek_radius: SimScalar,
    pub(super) pace: SimScalar,
    pub(super) clearance: SimScalar,
}

impl Game {
    /// Sends units to `destination`, after their current tasks if `append`
    pub fn order(
        &mut self,
        units: impl IntoIterator<Item = hecs::Entity>,
        destination: SimVec2,
        append: bool,
    ) {
        self.order_with_attack(units, destination, append, false, None);
    }

    pub fn attack_move(&mut self, units: Vec<hecs::Entity>, destination: SimVec2, append: bool) {
        self.order_with_attack(units, destination, append, true, None);
    }

    pub fn attack_target(
        &mut self,
        mut units: Vec<hecs::Entity>,
        target: hecs::Entity,
        append: bool,
    ) {
        let Some((owner, destination)) = self.target_info(target) else {
            return;
        };
        units.retain(|&id| {
            self.entities
                .get::<&TeamMember>(id)
                .is_ok_and(|t| t.0 != owner)
        });
        self.order_with_attack(units, destination, append, true, Some(target));
    }

    pub(super) fn refresh_attack_targets(&mut self) {
        // A unit killed on the preceding combat tick no longer interrupts its order.
        let lost: Vec<_> = self
            .entities
            .query::<(hecs::Entity, &Tasks)>()
            .iter()
            .filter_map(|(id, tasks)| {
                tasks
                    .combat_target
                    .filter(|&target| !self.entities.contains(target))
                    .map(|_| id)
            })
            .collect();
        for id in lost {
            self.entities
                .query_one_mut::<&mut Tasks>(id)
                .unwrap()
                .clear_combat();
            if let Ok(rotation) = self.entities.query_one_mut::<&mut super::Rotation>(id) {
                rotation.aim = None;
            }
        }
        let targets: Vec<_> = self
            .navigation
            .orders
            .iter()
            .filter_map(|(&id, o)| o.target.map(|t| (id, t)))
            .collect();
        for (id, target) in targets {
            if let Some((_, destination)) = self.target_info(target) {
                let order = self.navigation.orders.get_mut(&id).unwrap();
                if self.map.tiles.position_to_tile(order.destination)
                    != self.map.tiles.position_to_tile(destination)
                {
                    order.destination = destination;
                    order.anchor =
                        formation::anchor(&self.map, self.map_border, destination, order.clearance);
                    if !self.navigation.pending.contains(&id) {
                        self.navigation.pending.push_back(id);
                    }
                }
            } else {
                for (tasks, rotation) in self
                    .entities
                    .query_mut::<(&mut Tasks, &mut super::Rotation)>()
                {
                    if tasks.queue.front() == Some(&id) || tasks.following == Some(id) {
                        tasks.clear_combat();
                        rotation.aim = None;
                    }
                    tasks.queue.retain(|&queued| queued != id);
                    if tasks.following == Some(id) {
                        tasks.following = None;
                    }
                    if tasks.post.is_some_and(|p| p.order == id) {
                        tasks.post = None;
                    }
                }
            }
        }
    }

    fn order_with_attack(
        &mut self,
        units: impl IntoIterator<Item = hecs::Entity>,
        destination: SimVec2,
        append: bool,
        attack: bool,
        target: Option<hecs::Entity>,
    ) {
        assert!(
            destination.in_world_range(),
            "order outside supported world range"
        );
        let units: BTreeSet<_> = units
            .into_iter()
            .filter(|&unit| {
                self.entities
                    .satisfies::<(&super::Unit, &Tasks, &Position, &Collider)>(unit)
                    && self
                        .entities
                        .get::<&TeamMember>(unit)
                        .is_ok_and(|t| !self.is_eliminated(t.0))
            })
            .collect();

        if units.is_empty() {
            return;
        }

        let id = self.navigation.next_order;
        self.navigation.next_order += 1;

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

        self.navigation.orders.insert(
            id,
            Order {
                destination,
                arrival_radius,
                _attack: attack,
                target,
                forward,
                anchor: destination,
                seek_radius: arrival_radius,
                pace: s!(0),
                clearance: s!(0),
            },
        );
        self.navigation.pending.push_back(id);

        for unit in units {
            if let Ok(mut worker) = self.entities.get::<&mut super::Worker>(unit) {
                worker.pause();
            }
            let (tasks, rotation) = self
                .entities
                .query_one_mut::<(&mut Tasks, &mut super::Rotation)>(unit)
                .unwrap();
            tasks.economy = None;
            tasks.hold = None;
            if !append || tasks.patrol {
                if tasks.patrol {
                    tasks.following = None;
                }
                tasks.patrol = false;
                tasks.patrol_start = None;
                tasks.queue.clear();
                tasks.clear_combat();
                rotation.aim = None;
            }
            tasks.queue.push_back(id);
            tasks.post = None;
        }
        self.form_up(id);
    }

    /// Gives a post to every unit whose last order is `id`
    pub(super) fn form_up(&mut self, id: OrderId) {
        let mut units = Vec::new();
        let mut radius = s!(0);
        let mut pace = SimScalar::MAX;
        for (unit, pos, col, thrust, drag, kind, tasks) in self.entities.query_mut::<(
            hecs::Entity,
            &Position,
            &Collider,
            &super::Thrust,
            &super::Resistance,
            Option<&super::UnitKind>,
            &mut Tasks,
        )>() {
            if tasks.queue.back() == Some(&id) && !tasks.patrol {
                tasks.post = None;
                radius = radius.max(col.radius);
                pace = pace.min(div(thrust.0, drag.0));
                units.push((unit, pos.0, kind.map_or(1, |k| k.rank())));
            }
        }
        if units.is_empty() {
            return;
        }

        let order = self.navigation.orders.get_mut(&id).expect("queued order");
        let anchor = formation::anchor(&self.map, self.map_border, order.destination, radius);
        // Explicit targets move independently instead of docking at a formation
        // slot which might lie outside melee range.
        if order.target.is_some() {
            order.anchor = anchor;
            order.pace = pace;
            order.clearance = radius;
            return;
        }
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
        order.pace = pace;
        order.clearance = radius;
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
            let Some(order) = self.navigation.orders.get(&post.order) else {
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

    /// Lets units of one formation trade posts where that shortens the way,
    /// such as when one already standing is in front of one trying to get past
    pub(super) fn resort_posts(&mut self) {
        let orders = &self.navigation.orders;
        let mut groups: BTreeMap<OrderId, Vec<(hecs::Entity, SimVec2, SimScalar, Post, u8)>> =
            BTreeMap::new();
        for (unit, pos, col, tasks, kind) in self.entities.query_mut::<(
            hecs::Entity,
            &Position,
            &Collider,
            &Tasks,
            Option<&super::UnitKind>,
        )>() {
            let Some(&post) = tasks.active_post() else {
                continue;
            };
            let order = &orders[&post.order];
            // only units that have made it to the formation take part
            if pos.0.distance_squared(order.anchor)
                <= order.seek_radius.strict_mul(order.seek_radius)
            {
                groups.entry(post.order).or_default().push((
                    unit,
                    pos.0,
                    col.radius,
                    post,
                    kind.map_or(1, |k| k.rank()),
                ));
            }
        }

        for units in groups.values_mut() {
            units.sort_unstable_by_key(|&(unit, ..)| unit);

            // Search nearby units in both spatial axes. The candidate count is
            // bounded even for formations containing thousands of units.
            const NEIGHBORS: usize = 16;
            let mut by_x: Vec<_> = (0..units.len()).collect();
            let mut by_y = by_x.clone();
            by_x.sort_unstable_by_key(|&i| (units[i].1.x, units[i].1.y, units[i].0));
            by_y.sort_unstable_by_key(|&i| (units[i].1.y, units[i].1.x, units[i].0));
            let mut ranks = vec![[0; 2]; units.len()];
            for (axis, sorted) in [&by_x, &by_y].into_iter().enumerate() {
                for (rank, &i) in sorted.iter().enumerate() {
                    ranks[i][axis] = rank;
                }
            }
            let mut candidates = Vec::with_capacity(NEIGHBORS * 4 + 2);
            // a trade needs at least one unit that is not standing yet
            for a in 0..units.len() {
                let (unit, position, radius, post, rank) = units[a];
                if post.phase == PostPhase::Hold {
                    continue;
                }

                let mut best = None;
                let mut best_gain = RESORT_MIN_GAIN;
                candidates.clear();
                if units.len() <= 128 {
                    // Preserve exact post trading for small formations.
                    candidates.extend(0..units.len());
                } else {
                    for (axis, sorted) in [&by_x, &by_y].into_iter().enumerate() {
                        let rank = ranks[a][axis];
                        let lo = rank.saturating_sub(NEIGHBORS);
                        let hi = (rank + NEIGHBORS + 1).min(units.len());
                        candidates.extend_from_slice(&sorted[lo..hi]);
                    }
                }
                candidates.sort_unstable();
                candidates.dedup();
                for &b in &candidates {
                    let (_, other, other_radius, theirs, other_rank) = units[b];
                    if a == b || radius != other_radius || rank != other_rank {
                        continue;
                    }
                    let now = position
                        .distance_squared(post.position)
                        .strict_add(other.distance_squared(theirs.position));
                    let traded = position
                        .distance_squared(theirs.position)
                        .strict_add(other.distance_squared(post.position));
                    let gain = now.strict_sub(traded);

                    // the line checks are the expensive part, so they go last
                    if gain > best_gain
                        && self.map.can_pass(position, theirs.position, radius)
                        && self.map.can_pass(other, post.position, radius)
                    {
                        best = Some(b);
                        best_gain = gain;
                    }
                }

                let Some(b) = best else {
                    continue;
                };
                let (other_unit, _, _, theirs, _) = units[b];
                for (i, unit, position) in
                    [(a, unit, theirs.position), (b, other_unit, post.position)]
                {
                    let new = Post {
                        position,
                        phase: PostPhase::Seek,
                        ..post
                    };
                    units[i].3 = new;
                    let tasks = self.entities.query_one_mut::<&mut Tasks>(unit).unwrap();
                    tasks.post = Some(new);
                }
            }
        }
    }

    /// Stops units and forgets everything queued for them
    pub fn clear_orders(&mut self, units: impl IntoIterator<Item = hecs::Entity>) {
        for unit in units {
            if let Ok((tasks, rotation)) = self
                .entities
                .query_one_mut::<(&mut Tasks, &mut super::Rotation)>(unit)
            {
                *tasks = Tasks::default();
                rotation.aim = None;
            }
        }
    }

    pub(super) fn stop_units(&mut self, units: Vec<hecs::Entity>) {
        for &unit in &units {
            if let Ok(mut worker) = self.entities.get::<&mut super::Worker>(unit) {
                worker.stop();
            }
        }
        self.clear_orders(units);
    }

    pub fn hold_position(&mut self, units: Vec<hecs::Entity>) {
        for unit in units {
            if !self
                .entities
                .get::<&TeamMember>(unit)
                .is_ok_and(|t| !self.is_eliminated(t.0))
            {
                continue;
            }
            let Ok(pos) = self.entities.get::<&Position>(unit).map(|p| p.0) else {
                continue;
            };
            if let Ok(mut worker) = self.entities.get::<&mut super::Worker>(unit) {
                worker.pause();
            }
            if let Ok((tasks, rotation)) = self
                .entities
                .query_one_mut::<(&mut Tasks, &mut super::Rotation)>(unit)
            {
                *tasks = Tasks {
                    hold: Some(pos),
                    ..Tasks::default()
                };
                rotation.aim = None;
            }
        }
    }

    /// Patrol between the group's starting centroid and the selected point.
    pub fn patrol(&mut self, units: Vec<hecs::Entity>, destination: SimVec2) {
        self.patrol_with_append(units, destination, false);
    }

    pub(super) fn patrol_with_append(
        &mut self,
        mut units: Vec<hecs::Entity>,
        destination: SimVec2,
        append: bool,
    ) {
        if !destination.in_world_range() {
            return;
        }
        units.sort_unstable();
        units.dedup();
        units.retain(|&id| {
            self.entities
                .satisfies::<(&super::Unit, &Position, &Tasks, &Collider)>(id)
                && self
                    .entities
                    .get::<&TeamMember>(id)
                    .is_ok_and(|t| !self.is_eliminated(t.0))
        });
        if units.is_empty() {
            return;
        }
        let mut x = 0i64;
        let mut y = 0i64;
        for &id in &units {
            let p = if append {
                self.entities
                    .get::<&Tasks>(id)
                    .unwrap()
                    .queue
                    .back()
                    .and_then(|order| self.navigation.orders.get(order))
                    .map(|order| order.destination)
                    .unwrap_or_else(|| self.entities.get::<&Position>(id).unwrap().0)
            } else {
                self.entities.get::<&Position>(id).unwrap().0
            };
            x += p.x.to_bits();
            y += p.y.to_bits();
        }
        let n = units.len() as i64;
        let origin = vec2(SimScalar::from_bits(x / n), SimScalar::from_bits(y / n));
        if origin.distance_squared(destination) <= TILE_SIZE * TILE_SIZE {
            return;
        }
        let first = self.navigation.next_order;
        self.attack_move(units.clone(), destination, append);
        self.attack_move(units.clone(), origin, true);
        for id in units {
            let tasks = self.entities.query_one_mut::<&mut Tasks>(id).unwrap();
            tasks.patrol = true;
            tasks.patrol_start = Some(first);
            tasks.post = None;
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
            .query_mut::<(hecs::Entity, &super::Unit, &TeamMember)>()
            .into_iter()
            .filter(|(_, _, member)| member.0 == team)
            .map(|(unit, _, _)| unit)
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
            .query_mut::<(
                hecs::Entity,
                &super::Unit,
                &Position,
                &Collider,
                &TeamMember,
            )>()
            .into_iter()
            .filter(|(.., member)| member.0 == team)
            .map(|(unit, _, pos, col, _)| {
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
            .query_mut::<(hecs::Entity, &super::Unit, &Position, &TeamMember)>()
            .into_iter()
            .filter(|(_, _, pos, member)| {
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

        let mut paces = BTreeMap::<OrderId, SimScalar>::new();
        for (tasks, thrust, drag) in self
            .entities
            .query_mut::<(&Tasks, &super::Thrust, &super::Resistance)>()
        {
            used.extend(tasks.following);
            used.extend(tasks.queue.iter().copied());
            if let Some(&id) = tasks.queue.front() {
                active.insert(id);
                let speed = div(thrust.0, drag.0);
                paces
                    .entry(id)
                    .and_modify(|p| *p = (*p).min(speed))
                    .or_insert(speed);
            }
        }
        for (id, pace) in paces {
            if let Some(order) = self.navigation.orders.get_mut(&id) {
                order.pace = pace;
            }
        }

        self.navigation.orders.retain(|id, _| used.contains(id));
        self.navigation.flows.retain(|id, _| used.contains(id));
        self.navigation.pending.retain(|id| used.contains(id));

        active.into_iter().collect()
    }

    /// Moves units on to newly built fields, and to their next task once they arrive
    pub(super) fn advance_tasks(&mut self) {
        let (flows, orders, map) = (&self.navigation.flows, &self.navigation.orders, &self.map);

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

            if orders[&current].target.is_none()
                && tasks.combat_target.is_none()
                && !tasks.engaged
                && flows.contains_key(&next)
                && flow.reached(map, pos.0, orders[&current].arrival_radius)
            {
                tasks.queue.pop_front();
                if tasks.patrol_start.is_some_and(|first| current >= first) {
                    tasks.queue.push_back(current);
                }
                tasks.following = Some(next);
            }
        }
    }
}
