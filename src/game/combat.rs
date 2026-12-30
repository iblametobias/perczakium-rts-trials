//! Health, attacks and flat projectiles. Fixed point only.
//!
//! Runs after movement: index, target, attack, move projectiles, damage, despawn.

use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{Hash, Hasher},
};

use rayon::prelude::*;

use crate::{
    map::{Map, TILE_SIZE},
    s,
    sim_math::*,
    spatial_index::{SpacialIndex, SpacialyIndexable},
};

use super::{
    Building, BuildingId, Collider, Game, Position, Tasks, TeamMember, determinism::hash_vec2, units::PostPhase,
};

/// Cell size of the units index used to find targets
pub(super) const TARGET_CELL_SIZE: SimScalar = s!(32.0);

#[derive(Debug, Clone, Copy)]
pub struct Health {
    pub current: SimScalar,
    pub max: SimScalar,
}

impl Health {
    pub const fn full(max: SimScalar) -> Self {
        Self { current: max, max }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Attack {
    pub damage: SimScalar,
    /// Ticks from one attack to the next
    pub reload: u32,
    /// Both ranges are gaps between the edges of the two units
    pub min_range: SimScalar,
    pub range: SimScalar,
}

#[derive(Debug, Clone, Copy)]
pub struct Ranged {
    pub attack: Attack,
    /// Distance per second
    pub speed: SimScalar,
    pub radius: SimScalar,
    /// Lifetime in ticks
    pub ttl: u32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Weapons {
    pub melee: Option<Attack>,
    pub ranged: Option<Ranged>,
    pub(super) melee_cooldown: u32,
    pub(super) ranged_cooldown: u32,
}

impl Weapons {
    pub const fn new(melee: Option<Attack>, ranged: Option<Ranged>) -> Self {
        Self {
            melee,
            ranged,
            melee_cooldown: 0,
            ranged_cooldown: 0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Projectile {
    pub position: SimVec2,
    pub previous: SimVec2,
    pub velocity: SimVec2,
    pub radius: SimScalar,
    pub damage: SimScalar,
    pub ttl: u32,
    pub team: hecs::Entity,
}

impl Projectile {
    pub(super) fn hash_state(&self, hash: &mut impl Hasher) {
        hash_vec2(self.position, hash);
        hash_vec2(self.previous, hash);
        hash_vec2(self.velocity, hash);
        self.radius.to_bits().hash(hash);
        self.damage.to_bits().hash(hash);
        self.ttl.hash(hash);
        self.team.to_bits().get().hash(hash);
    }
}

pub(super) fn hash_unit(
    health: Option<&Health>,
    weapons: Option<&Weapons>,
    hash: &mut impl Hasher,
) {
    health.is_some().hash(hash);
    if let Some(health) = health {
        health.current.to_bits().hash(hash);
        health.max.to_bits().hash(hash);
    }

    let attack = |a: &Attack, hash: &mut dyn Hasher| {
        hash.write_i64(a.damage.to_bits());
        hash.write_u32(a.reload);
        hash.write_i64(a.min_range.to_bits());
        hash.write_i64(a.range.to_bits());
    };
    weapons.is_some().hash(hash);
    if let Some(w) = weapons {
        w.melee.is_some().hash(hash);
        if let Some(melee) = &w.melee {
            attack(melee, hash);
        }
        w.ranged.is_some().hash(hash);
        if let Some(ranged) = &w.ranged {
            attack(&ranged.attack, hash);
            ranged.speed.to_bits().hash(hash);
            ranged.radius.to_bits().hash(hash);
            ranged.ttl.hash(hash);
        }
        w.melee_cooldown.hash(hash);
        w.ranged_cooldown.hash(hash);
    }
}

#[derive(Clone, Copy)]
pub(super) struct Target {
    position: SimVec2,
    radius: SimScalar,
    entity: hecs::Entity,
    team: hecs::Entity,
}

impl SpacialyIndexable for Target {
    fn position(&self) -> SimVec2 {
        self.position
    }

    const DUMMY: Self = Self {
        position: SimVec2::ZERO,
        radius: s!(0),
        entity: hecs::Entity::DANGLING,
        team: hecs::Entity::DANGLING,
    };
}

struct Attacker {
    me: Target,
    weapons: Weapons,
}

enum HitTarget {
    Unit(hecs::Entity),
    Building(BuildingId),
}

enum Action {
    Melee(HitTarget, Attack),
    Shoot(SimVec2, Ranged),
}

struct Hit {
    target: HitTarget,
    damage: SimScalar,
}

/// Nearest enemy in the attack's range band with a clear path, ties by ID
fn acquire(
    index: &SpacialIndex<Target>,
    map: &Map,
    me: &Target,
    attack: &Attack,
    path_radius: SimScalar,
    max_radius: SimScalar,
) -> Option<Target> {
    let mut best: Option<(SimScalar, Target)> = None;
    let reach = attack.range + me.radius + max_radius;

    index.for_each_near(me.position, reach, |other| {
        if other.team == me.team {
            return;
        }
        let d2 = me.position.distance_squared(other.position);
        let touching = me.radius + other.radius;
        let far = attack.range + touching;
        // no minimum also covers units that overlap
        let near = if attack.min_range > s!(0) {
            attack.min_range + touching
        } else {
            s!(0)
        };
        if d2 > far.strict_mul(far) || d2 < near.strict_mul(near) {
            return;
        }
        if best.is_some_and(|(d, b)| (d, b.entity) <= (d2, other.entity)) {
            return;
        }
        // the line check is the expensive part, so it goes last
        if map.can_pass(me.position, other.position, path_radius) {
            best = Some((d2, *other));
        }
    });

    best.map(|(_, target)| target)
}

/// Find an enemy building in range with a clear path to its actual footprint.
fn acquire_building(
    buildings: &[Building],
    tiles: &BTreeMap<usize, BuildingId>,
    map: &Map,
    me: &Target,
    attack: &Attack,
    path_radius: SimScalar,
) -> Option<(BuildingId, SimVec2)> {
    let mut best = None;
    for b in buildings {
        if b.team == me.team { continue; }
        let max = b.max();
        let nearest = me.position.clamp(b.min, max);
        let delta = me.position - nearest;
        let far = attack.range + me.radius;
        if delta.x.abs() > far || delta.y.abs() > far { continue; }
        let d2 = delta.length_squared();
        let near = if attack.min_range > s!(0) { attack.min_range + me.radius } else { s!(0) };
        if d2 > far * far || d2 < near * near { continue; }
        if best.is_some_and(|(d, id, _)| (d, id) <= (d2, b.id)) { continue; }
        // Aim a fraction inside the building so the ray crosses its outermost tile.
        let inset = SimVec2::splat(s!(0.02));
        let aim = nearest.clamp(b.min + inset, max - inset);
        if sweep_walls(map, tiles, me.position, aim - me.position, path_radius)
            .is_some_and(|(_, hit)| hit == Some(b.id))
        {
            best = Some((d2, b.id, aim));
        }
    }
    best.map(|(_, id, aim)| (id, aim))
}

/// One action per tick. Prefer enemy units within each weapon's range band.
fn choose(
    index: &SpacialIndex<Target>,
    map: &Map,
    buildings: &[Building],
    tiles: &BTreeMap<usize, BuildingId>,
    attacker: &Attacker,
    max_radius: SimScalar,
) -> Option<Action> {
    let Attacker { me, weapons } = attacker;

    if let Some(melee) = weapons.melee {
        let target = acquire(index, map, me, &melee, s!(0), max_radius)
            .map(|t| HitTarget::Unit(t.entity))
            .or_else(|| acquire_building(buildings, tiles, map, me, &melee, s!(0))
                .map(|(id, _)| HitTarget::Building(id)));
        if let Some(target) = target {
            return (weapons.melee_cooldown == 0).then_some(Action::Melee(target, melee));
        }
    }

    let ranged = weapons.ranged.filter(|_| weapons.ranged_cooldown == 0)?;
    let target = acquire(index, map, me, &ranged.attack, ranged.radius, max_radius)
        .map(|t| t.position)
        .or_else(|| acquire_building(buildings, tiles, map, me, &ranged.attack, ranged.radius)
            .map(|(_, aim)| aim))?;
    Some(Action::Shoot(target, ranged))
}

/// First time in `0..=ONE` (as raw Q16) that a point moving from `p` by `d`
/// is within `radius` of `center`. Exact in integers
fn sweep_circle(p: SimVec2, d: SimVec2, center: SimVec2, radius: SimScalar) -> Option<i64> {
    let raw = |v: SimVec2| (i128::from(v.x.to_bits()), i128::from(v.y.to_bits()));
    let (mx, my) = raw(p - center);
    let (dx, dy) = raw(d);
    let r = i128::from(radius.to_bits());

    let c = mx * mx + my * my - r * r;
    if c <= 0 {
        return Some(0);
    }
    let a = dx * dx + dy * dy;
    let b = mx * dx + my * dy;
    if a == 0 || b >= 0 {
        return None;
    }
    let discriminant = b * b - a * c;
    if discriminant < 0 {
        return None;
    }
    let t = -b - discriminant.isqrt();
    (t <= a).then(|| ((t << 16) / a) as i64)
}

/// The same against an axis aligned box
fn sweep_box(p: SimVec2, d: SimVec2, min: SimVec2, max: SimVec2) -> Option<i64> {
    let (mut enter, mut exit) = (0i64, 1i64 << 16);
    for (p, d, lo, hi) in [(p.x, d.x, min.x, max.x), (p.y, d.y, min.y, max.y)] {
        let (p, d, lo, hi) = (p.to_bits(), d.to_bits(), lo.to_bits(), hi.to_bits());
        if d == 0 {
            if p < lo || p > hi {
                return None;
            }
            continue;
        }
        let a = ((lo - p) << 16) / d;
        let b = ((hi - p) << 16) / d;
        enter = enter.max(a.min(b));
        exit = exit.min(a.max(b));
    }
    (enter <= exit).then_some(enter)
}

/// When a moving circle first touches a wall. A box grown by a circle is two
/// boxes and four corner circles
fn sweep_walls(
    map: &Map,
    building_tiles: &BTreeMap<usize, BuildingId>,
    p: SimVec2,
    d: SimVec2,
    radius: SimScalar,
) -> Option<(i64, Option<BuildingId>)> {
    let grow = SimVec2::splat(radius);
    let a = map.tiles.position_to_tile(p.min(p + d) - grow);
    let b = map.tiles.position_to_tile(p.max(p + d) + grow);
    let mut first: Option<(i64, Option<BuildingId>)> = None;

    for y in a.y..=b.y {
        for x in a.x..=b.x {
            if !map.is_wall(ivec2(x, y)) {
                continue;
            }
            let owner = map.tiles.tile_to_index(ivec2(x, y)).and_then(|i| building_tiles.get(&i).copied());
            let min = map.tiles.tile_to_position(ivec2(x, y));
            let max = min + SimVec2::splat(TILE_SIZE);
            let wide = vec2(radius, s!(0));
            let tall = vec2(s!(0), radius);
            let boxes = [
                sweep_box(p, d, min - wide, max + wide),
                sweep_box(p, d, min - tall, max + tall),
            ];
            let corners = [min, max, vec2(min.x, max.y), vec2(max.x, min.y)]
                .map(|corner| sweep_circle(p, d, corner, radius));

            for t in boxes.into_iter().chain(corners).flatten() {
                let candidate = (t, owner);
                first = Some(first.map_or(candidate, |f| f.min(candidate)));
            }
        }
    }

    first
}

impl Game {
    pub fn projectiles(&self) -> &[Projectile] {
        &self.projectiles
    }

    pub(super) fn combat(&mut self) {
        // indexes, on positions as they are after movement
        self.rebuild_spacial_grid();
        let mut targets: Vec<Target> = self
            .entities
            .query_mut::<(hecs::Entity, &Position, &Collider, &TeamMember, &Health)>()
            .into_iter()
            .map(|(entity, pos, col, team, _)| Target {
                position: pos.0,
                radius: col.radius,
                entity,
                team: team.0,
            })
            .collect();
        targets.sort_unstable_by_key(|t| t.entity);
        let max_radius = targets.iter().map(|t| t.radius).max().unwrap_or_default();
        self.target_grid.rebuild(targets);

        let mut attackers = Vec::new();
        for (entity, pos, col, team, weapons, tasks) in self.entities.query_mut::<(
            hecs::Entity,
            &Position,
            &Collider,
            &TeamMember,
            &mut Weapons,
            &Tasks,
        )>() {
            weapons.melee_cooldown = weapons.melee_cooldown.saturating_sub(1);
            weapons.ranged_cooldown = weapons.ranged_cooldown.saturating_sub(1);

            let idle = tasks.queue.is_empty();
            let holding = tasks
                .active_post()
                .is_some_and(|post| post.phase == PostPhase::Hold);
            if idle || holding {
                attackers.push(Attacker {
                    me: Target {
                        position: pos.0,
                        radius: col.radius,
                        entity,
                        team: team.0,
                    },
                    weapons: *weapons,
                });
            }
        }
        attackers.sort_unstable_by_key(|a| a.me.entity);

        // targeting only reads, and collect keeps the order
        let (index, map, buildings, tiles) = (&self.target_grid, &self.map, &self.buildings, &self.building_tiles);
        let actions: Vec<Option<Action>> = attackers
            .par_iter()
            .map(|attacker| choose(index, map, buildings, tiles, attacker, max_radius))
            .collect();

        let mut hits = Vec::new();
        for (attacker, action) in attackers.iter().zip(actions) {
            let Some(action) = action else { continue };
            let me = attacker.me;
            let weapons = self
                .entities
                .query_one_mut::<&mut Weapons>(me.entity)
                .expect("attacker weapons");
            match action {
                Action::Melee(target, attack) => {
                    weapons.melee_cooldown = attack.reload;
                    hits.push(Hit {
                        target,
                        damage: attack.damage,
                    });
                }
                Action::Shoot(at, ranged) => {
                    weapons.ranged_cooldown = ranged.attack.reload;
                    let mut direction = (at - me.position).normalize_or_zero();
                    if direction == SimVec2::ZERO {
                        direction = SimVec2::X;
                    }
                    self.projectiles.push(Projectile {
                        position: me.position,
                        previous: me.position,
                        velocity: direction * ranged.speed,
                        radius: ranged.radius,
                        damage: ranged.attack.damage,
                        ttl: ranged.ttl,
                        team: me.team,
                    });
                }
            }
        }

        self.move_projectiles(max_radius, &mut hits);
        self.apply_hits(hits);
    }

    fn move_projectiles(&mut self, max_radius: SimScalar, hits: &mut Vec<Hit>) {
        let (grid, map, entities) = (&self.spacial_grid, &self.map, &self.entities);
        let (building_tiles, buildings) = (&self.building_tiles, &self.buildings);
        let border = self.map_border;

        self.projectiles.retain_mut(|shot| {
            let step = shot.velocity * TICK_DT;
            let wall = sweep_walls(map, building_tiles, shot.position, step, shot.radius);

            let mut hit: Option<(i64, hecs::Entity)> = None;
            let middle = shot.position + step / s!(2);
            let reach = step.length() / s!(2) + shot.radius + max_radius + s!(0.1);
            grid.for_each_near(middle, reach, |body| {
                let Some(t) = sweep_circle(
                    shot.position,
                    step,
                    body.position,
                    shot.radius + body.radius,
                ) else {
                    return;
                };
                if hit.is_some_and(|best| best <= (t, body.entity)) {
                    return;
                }
                let enemy = entities
                    .get::<&TeamMember>(body.entity)
                    .is_ok_and(|team| team.0 != shot.team);
                if enemy && entities.satisfies::<&Health>(body.entity) {
                    hit = Some((t, body.entity));
                }
            });

            // a wall wins a tie
            if let Some((t, target)) = hit
                && wall.is_none_or(|(w, _)| t < w)
            {
                hits.push(Hit {
                    target: HitTarget::Unit(target),
                    damage: shot.damage,
                });
                return false;
            }
            if let Some((_, owner)) = wall {
                if let Some(id) = owner
                    && let Ok(i) = buildings.binary_search_by_key(&id, |b| b.id)
                    && buildings[i].team != shot.team
                {
                    hits.push(Hit { target: HitTarget::Building(id), damage: shot.damage });
                }
                return false;
            }

            shot.previous = shot.position;
            shot.position += step;
            shot.ttl = shot.ttl.saturating_sub(1);
            let p = shot.position;
            shot.ttl > 0 && p.x >= s!(0) && p.y >= s!(0) && p.x <= border.x && p.y <= border.y
        });
    }

    /// Melee hits by attacker ID, then projectiles oldest first
    fn apply_hits(&mut self, hits: Vec<Hit>) {
        let mut dead = BTreeSet::new();
        for hit in hits {
            let target = match hit.target {
                HitTarget::Building(id) => {
                    self.damage_building(id, hit.damage);
                    continue;
                }
                HitTarget::Unit(id) => id,
            };
            let Ok(health) = self.entities.query_one_mut::<&mut Health>(target) else {
                continue;
            };
            health.current = (health.current - hit.damage).max(s!(0));
            if health.current == s!(0) {
                dead.insert(target);
            }
        }
        // a fixed despawn order keeps the IDs of later spawns the same
        for unit in dead {
            self.entities.despawn(unit).expect("dead unit");
        }
    }
}

#[cfg(test)]
mod tests;
