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
    spatial_index::{SpatialIndex, SpatiallyIndexable},
};

use super::{
    Building, Collider, Game, Position, Tasks, TeamMember, determinism::hash_vec2, units::PostPhase,
};

/// Cell size of the units index used to find targets
pub(super) const TARGET_CELL_SIZE: SimScalar = s!(32.0);

#[derive(Debug, Clone, Copy)]
pub struct Health {
    pub current: SimScalar,
    pub max: SimScalar,
    pub armor: SimScalar,
}

impl Health {
    pub const fn armored(max: SimScalar, armor: SimScalar) -> Self {
        Self {
            current: max,
            max,
            armor,
        }
    }
    pub fn apply_damage(&mut self, damage: SimScalar) {
        self.current = (self.current - (damage - self.armor).max(s!(0))).max(s!(0));
    }
    pub const fn full(max: SimScalar) -> Self {
        Self {
            current: max,
            max,
            armor: s!(0),
        }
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
    pub splash: bool,
    pub(super) melee_cooldown: u32,
    pub(super) ranged_cooldown: u32,
}

impl Weapons {
    pub const fn with_splash(mut self) -> Self {
        self.splash = true;
        self
    }
    pub const fn new(melee: Option<Attack>, ranged: Option<Ranged>) -> Self {
        Self {
            melee,
            ranged,
            splash: false,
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
    pub splash: bool,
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
        self.splash.hash(hash);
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
        health.armor.to_bits().hash(hash);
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
        w.splash.hash(hash);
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

impl SpatiallyIndexable for Target {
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

// Derived geometry only. Avoid per-attacker ECS borrows in the parallel scan.
struct BuildingTarget {
    id: hecs::Entity,
    team: hecs::Entity,
    min: SimVec2,
    max: SimVec2,
}

struct Attacker {
    me: Target,
    weapons: Weapons,
    target: Option<hecs::Entity>,
    locked: Option<hecs::Entity>,
    vision: SimScalar,
    attacking_move: bool,
}

enum Action {
    Melee(hecs::Entity, Attack),
    Shoot(SimVec2, Ranged),
}

struct Hit {
    target: hecs::Entity,
    damage: SimScalar,
}

/// Nearest enemy in the attack's range band with a clear path, ties by ID
fn acquire(
    index: &SpatialIndex<Target>,
    map: &Map,
    me: &Target,
    attack: &Attack,
    projectile: Option<SimScalar>,
    tiles: &BTreeMap<usize, hecs::Entity>,
    max_radius: SimScalar,
    target: Option<hecs::Entity>,
) -> Option<Target> {
    let mut best: Option<(SimScalar, Target)> = None;
    let reach = attack.range + me.radius + max_radius;

    index.for_each_near(me.position, reach, |other| {
        if other.team == me.team || target.is_some_and(|t| t != other.entity) {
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
        if projectile.map_or_else(
            || map.can_pass(me.position, other.position, s!(0)),
            |radius| {
                sweep_walls(
                    map,
                    tiles,
                    me.position,
                    other.position - me.position,
                    radius,
                )
                .is_none()
            },
        ) {
            best = Some((d2, *other));
        }
    });

    best.map(|(_, target)| target)
}

/// Find an enemy building in range with a clear path to its actual footprint.
fn acquire_building(
    buildings: &[BuildingTarget],
    tiles: &BTreeMap<usize, hecs::Entity>,
    map: &Map,
    me: &Target,
    attack: &Attack,
    path_radius: SimScalar,
    target: Option<hecs::Entity>,
) -> Option<(hecs::Entity, SimVec2)> {
    let mut best = None;
    for b in buildings {
        if b.team == me.team || target.is_some_and(|t| t != b.id) {
            continue;
        }
        let max = b.max;
        let nearest = me.position.clamp(b.min, max);
        let delta = me.position - nearest;
        let far = attack.range + me.radius;
        if delta.x.abs() > far || delta.y.abs() > far {
            continue;
        }
        let d2 = delta.length_squared();
        let near = if attack.min_range > s!(0) {
            attack.min_range + me.radius
        } else {
            s!(0)
        };
        if d2 > far * far || d2 < near * near {
            continue;
        }
        if best.is_some_and(|(d, id, _)| (d, id) <= (d2, b.id)) {
            continue;
        }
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
    index: &SpatialIndex<Target>,
    map: &Map,
    buildings: &[BuildingTarget],
    tiles: &BTreeMap<usize, hecs::Entity>,
    attacker: &Attacker,
    max_radius: SimScalar,
) -> Option<Action> {
    let Attacker {
        me,
        weapons,
        target,
        attacking_move,
        ..
    } = attacker;

    if let Some(melee) = weapons.melee {
        let target = acquire(index, map, me, &melee, None, tiles, max_radius, *target)
            .map(|t| t.entity)
            .or_else(|| {
                acquire_building(buildings, tiles, map, me, &melee, s!(0), *target)
                    .map(|(id, _)| id)
            });
        if let Some(target) = target {
            return Some(Action::Melee(target, melee));
        }
    }

    let ranged = weapons
        .ranged
        .filter(|_| weapons.splash || *attacking_move || weapons.ranged_cooldown == 0)?;
    let target = acquire(
        index,
        map,
        me,
        &ranged.attack,
        Some(ranged.radius),
        tiles,
        max_radius,
        *target,
    )
    .map(|t| t.position)
    .or_else(|| {
        acquire_building(
            buildings,
            tiles,
            map,
            me,
            &ranged.attack,
            ranged.radius,
            *target,
        )
        .map(|(_, aim)| aim)
    })?;
    Some(Action::Shoot(target, ranged))
}

/// A locked unit or building. Geometry is relative to the attacker.
#[derive(Clone, Copy)]
struct Focus {
    id: hecs::Entity,
    point: SimVec2,
    aim: SimVec2,
    radius: SimScalar,
    building: bool,
}

impl Focus {
    fn unit(t: Target) -> Self {
        Self {
            id: t.entity,
            point: t.position,
            aim: t.position,
            radius: t.radius,
            building: false,
        }
    }

    fn building(b: &BuildingTarget, pos: SimVec2) -> Self {
        let inset = SimVec2::splat(s!(0.02));
        let point = pos.clamp(b.min, b.max);
        Self {
            id: b.id,
            point,
            aim: point.clamp(b.min + inset, b.max - inset),
            radius: s!(0),
            building: true,
        }
    }

    fn clear(
        &self,
        map: &Map,
        tiles: &BTreeMap<usize, hecs::Entity>,
        from: SimVec2,
        radius: SimScalar,
        projectile: bool,
    ) -> bool {
        if self.building {
            sweep_walls(map, tiles, from, self.aim - from, radius)
                .is_some_and(|(_, hit)| hit == Some(self.id))
        } else if projectile {
            map.can_shoot(from, self.point)
                && (radius == s!(0)
                    || sweep_walls(map, tiles, from, self.point - from, radius).is_none())
        } else {
            map.can_pass(from, self.point, radius)
        }
    }

    fn visible(
        &self,
        me: &Target,
        vision: SimScalar,
        map: &Map,
        tiles: &BTreeMap<usize, hecs::Entity>,
    ) -> bool {
        me.position.distance_squared(self.point) <= vision * vision
            && self.clear(map, tiles, me.position, s!(0), true)
    }

    fn in_range(&self, me: &Target, attack: &Attack) -> bool {
        let d2 = me.position.distance_squared(self.point);
        let touching = me.radius + self.radius;
        let far = attack.range + touching;
        let near = if attack.min_range > s!(0) {
            attack.min_range + touching
        } else {
            s!(0)
        };
        d2 <= far * far && d2 >= near * near
    }

    fn action(
        &self,
        me: &Target,
        weapons: &Weapons,
        map: &Map,
        tiles: &BTreeMap<usize, hecs::Entity>,
    ) -> Option<Action> {
        if let Some(melee) = weapons.melee
            && self.in_range(me, &melee)
            && self.clear(map, tiles, me.position, s!(0), false)
        {
            return Some(Action::Melee(self.id, melee));
        }
        let ranged = weapons.ranged?;
        if self.in_range(me, &ranged.attack)
            && self.clear(map, tiles, me.position, ranged.radius, true)
        {
            Some(Action::Shoot(self.aim, ranged))
        } else {
            None
        }
    }

    fn pursuit(&self, me: &Target, weapons: &Weapons, map: &Map, local: bool) -> Option<SimVec2> {
        let offset = self.point - me.position;
        let dir = offset.normalize_or_zero();
        let touching = me.radius + self.radius;
        let attack = weapons.melee.or(weapons.ranged.map(|r| r.attack))?;
        let distance = offset.length();
        let backwards = attack.min_range > s!(0) && distance < attack.min_range + touching;
        let dir = if backwards { -dir } else { dir };
        // Approach the edge of weapon range rather than the target's centre.
        // This also avoids asking for a path into a building's footprint.
        let step = if backwards {
            attack.min_range + touching - distance + s!(1)
        } else {
            (distance - touching - attack.range + s!(0.25)).max(s!(1))
        };
        let goal = me.position + dir * step;
        if map.can_pass(me.position, goal, me.radius) {
            return Some(dir);
        }
        if !local && !backwards {
            return None;
        } // explicit orders have a shared flow
        // A visible target near a wall may have a blocked straight approach.
        // Try cheap local turns, without starting a flow job for every unit.
        let side = dir.perp();
        for heading in [
            dir,
            (dir + side).normalize_or_zero(),
            (dir - side).normalize_or_zero(),
            side,
            -side,
        ] {
            if map.can_pass(me.position, me.position + heading * s!(4), me.radius) {
                return Some(heading);
            }
        }
        Some(SimVec2::ZERO)
    }
}

fn lookup_focus(
    id: hecs::Entity,
    me: &Target,
    targets: &[Target],
    buildings: &[BuildingTarget],
) -> Option<Focus> {
    if let Ok(i) = targets.binary_search_by_key(&id, |t| t.entity) {
        return (targets[i].team != me.team).then(|| Focus::unit(targets[i]));
    }
    let b = &buildings[buildings.binary_search_by_key(&id, |b| b.id).ok()?];
    (b.team != me.team).then(|| Focus::building(b, me.position))
}

/// Acquire only when no visible target is locked. Prefer units, break ties by ID.
fn vision_target(
    index: &SpatialIndex<Target>,
    buildings: &[BuildingTarget],
    map: &Map,
    tiles: &BTreeMap<usize, hecs::Entity>,
    attacker: &Attacker,
) -> Option<Focus> {
    let me = &attacker.me;
    let mut best = None;
    index.for_each_near(me.position, attacker.vision, |other| {
        if other.team == me.team {
            return;
        }
        let focus = Focus::unit(*other);
        let key = (me.position.distance_squared(focus.point), focus.id);
        if best.is_some_and(|(k, _)| k <= key) || !focus.visible(me, attacker.vision, map, tiles) {
            return;
        }
        best = Some((key, focus));
    });
    if let Some((_, focus)) = best {
        return Some(focus);
    }
    // Preserve automatic attacks on hostile buildings, but only when visible.
    for building in buildings {
        if building.team == me.team {
            continue;
        }
        let focus = Focus::building(building, me.position);
        let key = (me.position.distance_squared(focus.point), focus.id);
        if best.is_some_and(|(k, _)| k <= key) || !focus.visible(me, attacker.vision, map, tiles) {
            continue;
        }
        best = Some((key, focus));
    }
    best.map(|(_, focus)| focus)
}

struct Decision {
    focus: Option<hecs::Entity>,
    pursuit: Option<SimVec2>,
    action: Option<Action>,
}

fn decide(
    index: &SpatialIndex<Target>,
    targets: &[Target],
    map: &Map,
    buildings: &[BuildingTarget],
    tiles: &BTreeMap<usize, hecs::Entity>,
    attacker: &Attacker,
    max_radius: SimScalar,
) -> Decision {
    let me = &attacker.me;
    if !attacker.attacking_move {
        return Decision {
            focus: None,
            pursuit: None,
            action: choose(index, map, buildings, tiles, attacker, max_radius),
        };
    }
    if attacker.weapons.melee.is_none() && attacker.weapons.ranged.is_none() {
        return Decision {
            focus: None,
            pursuit: None,
            action: None,
        };
    }
    let focus = if let Some(id) = attacker.target {
        // Explicit targets need not be visible and are never replaced automatically.
        lookup_focus(id, me, targets, buildings)
    } else {
        attacker
            .locked
            .and_then(|id| lookup_focus(id, me, targets, buildings))
            .filter(|f| f.visible(me, attacker.vision, map, tiles))
            .or_else(|| vision_target(index, buildings, map, tiles, attacker))
    };
    let Some(focus) = focus else {
        return Decision {
            focus: None,
            pursuit: None,
            action: None,
        };
    };
    let action = focus.action(me, &attacker.weapons, map, tiles);
    let pursuit = if action.is_none() {
        focus.pursuit(me, &attacker.weapons, map, attacker.target.is_none())
    } else {
        None
    };
    Decision {
        focus: Some(focus.id),
        pursuit,
        action,
    }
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
    building_tiles: &BTreeMap<usize, hecs::Entity>,
    p: SimVec2,
    d: SimVec2,
    radius: SimScalar,
) -> Option<(i64, Option<hecs::Entity>)> {
    let grow = SimVec2::splat(radius);
    let a = map.tiles.position_to_tile(p.min(p + d) - grow);
    let b = map.tiles.position_to_tile(p.max(p + d) + grow);
    let mut first: Option<(i64, Option<hecs::Entity>)> = None;

    for y in a.y..=b.y {
        for x in a.x..=b.x {
            if !map.tiles.get(ivec2(x, y)).is_some_and(|t| t.blocks_shots()) {
                continue;
            }
            let owner = map
                .tiles
                .tile_to_index(ivec2(x, y))
                .and_then(|i| building_tiles.get(&i).copied());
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

/// Damage at one tile is the nominal damage. Cap the inner radius to avoid a singularity.
pub fn splash_damage(damage: SimScalar, distance_squared: SimScalar) -> SimScalar {
    let reference = TILE_SIZE * TILE_SIZE;
    div(damage * reference, distance_squared.max(reference))
}

fn splash_hits(
    shot: &Projectile,
    impact: SimVec2,
    grid: &SpatialIndex<super::Body>,
    entities: &hecs::World,
    buildings: &[BuildingTarget],
    hits: &mut Vec<Hit>,
) {
    let radius = TILE_SIZE * s!(4.24264);
    let mut nearby = Vec::new();
    grid.for_each_near(impact, radius, |body| {
        let d2 = body.position.distance_squared(impact);
        if d2 <= radius * radius
            && entities
                .get::<&TeamMember>(body.entity)
                .is_ok_and(|t| t.0 != shot.team)
            && entities.satisfies::<&Health>(body.entity)
        {
            nearby.push((body.entity, d2));
        }
    });
    nearby.sort_unstable_by_key(|(id, _)| *id);
    for (id, d2) in nearby {
        hits.push(Hit {
            target: id,
            damage: splash_damage(shot.damage, d2),
        });
    }
    for b in buildings {
        let d2 = impact.distance_squared(impact.clamp(b.min, b.max));
        if b.team != shot.team && d2 <= radius * radius {
            hits.push(Hit {
                target: b.id,
                damage: splash_damage(shot.damage, d2),
            });
        }
    }
}

impl Game {
    pub fn attack_target_at(
        &self,
        team: hecs::Entity,
        point: SimVec2,
        reach: SimScalar,
    ) -> Option<hecs::Entity> {
        let reach = reach.clamp(s!(4), s!(100));
        self.building_sites()
            .into_iter()
            .find(|b| {
                b.team != team
                    && point.x >= b.min.x
                    && point.y >= b.min.y
                    && point.x < b.max().x
                    && point.y < b.max().y
            })
            .map(|b| b.id)
            .or_else(|| {
                self.entities
                    .query::<(hecs::Entity, &Position, &Collider, &TeamMember, &Health)>()
                    .iter()
                    .filter(|(_, p, c, t, _)| {
                        t.0 != team
                            && p.0.distance_squared(point)
                                <= c.radius.max(reach) * c.radius.max(reach)
                    })
                    .min_by_key(|(id, p, ..)| (p.0.distance_squared(point), *id))
                    .map(|(id, ..)| id)
            })
    }

    pub(super) fn target_info(&self, target: hecs::Entity) -> Option<(hecs::Entity, SimVec2)> {
        if let Some(b) = super::building::building_site(&self.entities, target) {
            return Some((b.team, (b.min + b.max()) / s!(2)));
        }
        if !self.entities.satisfies::<(&super::Unit, &Health)>(target) {
            return None;
        }
        Some((
            self.entities.get::<&TeamMember>(target).ok()?.0,
            self.entities.get::<&Position>(target).ok()?.0,
        ))
    }

    pub fn projectiles(&self) -> &[Projectile] {
        &self.combat_state.projectiles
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
        let eliminated: BTreeSet<_> = self
            .entities
            .query::<(hecs::Entity, &super::Eliminated)>()
            .iter()
            .map(|(id, _)| id)
            .collect();
        self.combat_state
            .target_grid
            .rebuild(targets.iter().copied());
        let mut attackers = Vec::new();
        for (entity, pos, col, team, weapons, tasks, rotation, vision) in
            self.entities.query_mut::<(
                hecs::Entity,
                &Position,
                &Collider,
                &TeamMember,
                &mut Weapons,
                &mut Tasks,
                &mut super::Rotation,
                &super::VisionRange,
            )>()
        {
            weapons.melee_cooldown = weapons.melee_cooldown.saturating_sub(1);
            weapons.ranged_cooldown = weapons.ranged_cooldown.saturating_sub(1);

            let idle = tasks.queue.is_empty();
            let holding = tasks
                .active_post()
                .is_some_and(|post| post.phase == PostPhase::Hold);
            let order = tasks
                .queue
                .front()
                .and_then(|id| self.navigation.orders.get(id));
            let attack = order.is_some_and(|o| o._attack);
            let locked = tasks.combat_target;
            tasks.clear_combat();
            rotation.aim = None;
            if !eliminated.contains(&team.0) && (idle || holding || attack) {
                attackers.push(Attacker {
                    me: Target {
                        position: pos.0,
                        radius: col.radius,
                        entity,
                        team: team.0,
                    },
                    weapons: *weapons,
                    target: order.and_then(|o| o.target),
                    locked,
                    vision: vision.0,
                    attacking_move: attack,
                });
            }
        }
        attackers.sort_unstable_by_key(|a| a.me.entity);

        // targeting only reads, and collect keeps the order
        let buildings: Vec<_> = self
            .building_sites()
            .into_iter()
            .map(|b| BuildingTarget {
                id: b.id,
                team: b.team,
                min: b.min,
                max: b.max(),
            })
            .collect();
        let (index, map, tiles) = (
            &self.combat_state.target_grid,
            &self.map,
            &self.navigation.building_tiles,
        );
        let decisions: Vec<Decision> = attackers
            .par_iter()
            .map(|attacker| {
                decide(
                    index, &targets, map, &buildings, tiles, attacker, max_radius,
                )
            })
            .collect();

        let mut hits = Vec::new();
        for (attacker, decision) in attackers.iter().zip(decisions) {
            if decision.focus.is_none() && decision.action.is_none() {
                continue;
            }
            let me = attacker.me;
            let (weapons, tasks, rotation) = self
                .entities
                .query_one_mut::<(&mut Weapons, &mut Tasks, &mut super::Rotation)>(me.entity)
                .expect("attacker weapons");
            tasks.combat_target = decision.focus;
            tasks.pursuit = decision.pursuit;
            tasks.engaged = attacker.attacking_move && decision.action.is_some();
            let Some(action) = decision.action else {
                continue;
            };
            match action {
                Action::Melee(target, attack) => {
                    if weapons.melee_cooldown != 0 {
                        continue;
                    }
                    weapons.melee_cooldown = attack.reload;
                    hits.push(Hit {
                        target,
                        damage: attack.damage,
                    });
                }
                Action::Shoot(at, ranged) => {
                    if weapons.splash {
                        let aim = (at - me.position).normalize_or_zero();
                        rotation.aim = Some(aim);
                        if rotation.forward.dot(aim) < s!(0.999) {
                            continue;
                        }
                    }
                    if weapons.ranged_cooldown != 0 {
                        continue;
                    }
                    weapons.ranged_cooldown = ranged.attack.reload;
                    let mut direction = (at - me.position).normalize_or_zero();
                    if direction == SimVec2::ZERO {
                        direction = SimVec2::X;
                    }
                    self.combat_state.projectiles.push(Projectile {
                        position: me.position,
                        previous: me.position,
                        velocity: direction * ranged.speed,
                        radius: ranged.radius,
                        damage: ranged.attack.damage,
                        ttl: ranged.ttl,
                        team: me.team,
                        splash: weapons.splash,
                    });
                }
            }
        }

        // Towers are fixed defenses. Fire directly at the nearest visible
        // hostile unit from the edge of the footprint (no projectile in own wall).
        for b in self.building_sites() {
            if b.construction != 0 || eliminated.contains(&b.team) {
                continue;
            }
            let Some(attack) = (Building { kind: b.kind })
                .building_type()
                .stats()
                .direct_attack
            else {
                continue;
            };
            let (grid, map) = (&self.combat_state.target_grid, &self.map);
            let cd = self
                .entities
                .query_one_mut::<&mut super::building::TowerCooldown>(b.id)
                .unwrap();
            cd.0 = cd.0.saturating_sub(1);
            if cd.0 != 0 {
                continue;
            }
            let center = (b.min + b.max()) / s!(2);
            let max = b.max();
            let mut best = None;
            grid.for_each_near(center, attack.range + b.size + max_radius, |other| {
                if other.team == b.team || eliminated.contains(&other.team) {
                    return;
                }
                let edge = other.position.clamp(b.min, max);
                let delta = other.position - edge;
                let d2 = delta.length_squared();
                let reach = attack.range + other.radius;
                if d2 < attack.min_range * attack.min_range
                    || d2 > reach * reach
                    || best.is_some_and(|candidate| candidate <= (d2, other.entity))
                {
                    return;
                }
                let from = edge + delta.normalize_or_zero() * s!(0.1);
                if map.can_shoot(from, other.position) {
                    best = Some((d2, other.entity));
                }
            });
            if let Some((_, target)) = best {
                cd.0 = attack.reload;
                hits.push(Hit {
                    target,
                    damage: attack.damage,
                });
            }
        }
        self.move_projectiles(max_radius, &buildings, &mut hits);
        self.apply_hits(hits);
    }

    fn move_projectiles(
        &mut self,
        max_radius: SimScalar,
        buildings: &[BuildingTarget],
        hits: &mut Vec<Hit>,
    ) {
        let (grid, map, entities) = (&self.physics.spacial_grid, &self.map, &self.entities);
        let building_tiles = &self.navigation.building_tiles;
        let border = self.map_border;

        self.combat_state.projectiles.retain_mut(|shot| {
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
                if shot.splash {
                    splash_hits(
                        shot,
                        shot.position + step * SimScalar::from_bits(t),
                        grid,
                        entities,
                        buildings,
                        hits,
                    );
                } else {
                    hits.push(Hit {
                        target: target,
                        damage: shot.damage,
                    });
                }
                return false;
            }
            if let Some((t, owner)) = wall {
                if shot.splash {
                    splash_hits(
                        shot,
                        shot.position + step * SimScalar::from_bits(t),
                        grid,
                        entities,
                        buildings,
                        hits,
                    );
                } else if let Some(id) = owner
                    && let Ok(i) = buildings.binary_search_by_key(&id, |b| b.id)
                    && buildings[i].team != shot.team
                {
                    hits.push(Hit {
                        target: id,
                        damage: shot.damage,
                    });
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
            let target = hit.target;
            if self.entities.satisfies::<&Building>(target) {
                self.damage_building(target, hit.damage);
                continue;
            }
            let Ok(health) = self.entities.query_one_mut::<&mut Health>(target) else {
                continue;
            };
            health.apply_damage(hit.damage);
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
