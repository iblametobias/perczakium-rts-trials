// Units marching as one block.
//
// A formation is a lattice of slots around a centre. The centre walks the
// order's flow field and every member steers to its own slot. This file is the
// geometry and the march; `game/formations.js` keeps it in step with the units.

import {
  ONE, TICK_DT, X, ZERO, s, mul, div, sqrt, isqrt, clampScalar, floorScalar, vec2, add, sub,
  scale, divide, perp, abs, dot, lengthSquared, length, distance, distanceSquared, equals,
  isZero, normalizeOrZero, clampLengthMax,
} from './sim_math.js';
import { TILE_SIZE } from './map.js';

/**
 * Room between two neighbours' edges. More than avoidance asks for (checked in
 * `physics`), so units standing in their slots leave each other alone
 */
export const SLOT_GAP = s(1);
/** A block is this many times wider than it is deep */
const WIDTH_TO_DEPTH = 2;
/** Share of the slowest member's speed, so that those behind can catch up */
const MARCH_SPEED = s(0.8);
/** Seconds for the centre to get up to speed */
const SPEED_UP_TIME = s(1);
/** The centre slows down as members fall behind, and is slowest at this many slots */
const MAX_LAG = s(4);
/** It never stops for them: someone may be stuck for good */
const MIN_PACE = s(0.25);
/** Cosine of the turn from which members take new slots instead of wheeling (60 degrees) */
const RESHUFFLE_COS = s(0.5);
/** Ticks between two assignments of slots, or a fight would keep everyone shuffling */
const RECOMPUTE_TICKS = 20;
/** Slots are traded once in this many ticks */
const TRADE_TICKS = 4;
/** A unit slower than this share of its top speed, next to the block, is stuck */
const STUCK_FRACTION = s(0.25);
/** Kept between the centre and walls, as if it were a large unit */
const CENTER_RADIUS = s(2);
/** How hard a member pulls towards its slot, in speed per unit of distance */
const SLOT_PULL = s(2);
/** Slots from its own at which a unit stops avoiding others */
const IN_PLACE = s(2);

/** Position relative to the centre of a lattice */
function lattice(ranks, files, spacing, forward, member) {
  const x = Math.floor(member / files);
  const y = member % files;
  // twice the offset is a whole number, so both halves of a block mirror exactly
  const twice = (i, count) => (2 * i + 1 - count) * spacing;
  const p = divide(vec2(twice(x, ranks), twice(y, files)), s(2));
  return add(scale(forward, p.x), scale(perp(forward), p.y));
}

/** The part steering needs */
export class Frame {
  constructor(formation, anchor, forward, velocity, spacing, ranks, files) {
    this.formation = formation;
    this.anchor = anchor;
    this.forward = forward;
    this.velocity = velocity;
    this.spacing = spacing;
    this.ranks = ranks;
    this.files = files;
  }

  slot(slot) {
    return add(this.anchor, lattice(this.ranks, this.files, this.spacing, this.forward, slot));
  }

  /**
   * Speed that takes a unit to its slot and keeps it there, and whether it is
   * close enough to count as in place. `null` if a wall is in the way
   */
  velocityToSlot(map, member, position) {
    const slot = this.slot(member);
    const off = sub(slot, position);
    if (!map.canSee(position, slot)) return null;
    const near = mul(this.spacing, IN_PLACE);
    return {
      velocity: add(this.velocity, scale(off, SLOT_PULL)),
      inPlace: lengthSquared(off) <= mul(near, near),
    };
  }
}

/**
 * Lives on an entity of its own for as long as someone carries out the order.
 *
 * A recruit is `{entity, position, velocity, radius, maxSpeed, slot}`, with
 * `slot` null if it has none in this formation. Recruits come sorted by entity.
 */
export class Formation {
  goal = ZERO;
  /** Unit vector */
  forward = ZERO;
  /** Walks the path. The block is drawn around `anchor` instead */
  center = ZERO;
  /** `center`, moved so that the block does not stick out of the map */
  anchor = ZERO;
  /** How far `anchor` moved on the last tick, per second */
  velocity = ZERO;
  speed = 0;
  desiredVelocity = 0;
  desiredAcceleration = 0;
  desiredSpacing = 0;
  /** Ranks and files of the lattice slots are numbered in, rear rank first */
  dimensions = [0, 0];
  /** The same without the rings added around the block to get past walls */
  block = [0, 0];
  /** By entity */
  members = [];
  requireRecompute = false;
  /** Tick of the last assignment */
  recomputed = 0;
  arrived = false;

  /** Forms up where the recruits are. There has to be at least one */
  static create(map, flow, recruits) {
    const count = recruits.length * ONE;
    // divided first: the sum of many positions could leave the scalar range
    const mean = (of) => recruits.reduce((sum, r) => add(sum, divide(of(r), count)), ZERO);
    const center = mean((r) => r.position);

    const f = new Formation();
    f.goal = flow.goal;
    f.center = center;
    f.requireRecompute = true;
    // the middle of a group around a wall may be somewhere no unit can be
    const nearest = f.nearest(recruits, () => true);
    if ((nearest !== null && !map.canSee(nearest, center)) || !flow.reaches(center)) {
      f.center = f.nearest(recruits, (p) => flow.reaches(p)) ?? nearest ?? center;
    }
    f.anchor = f.center;
    f.forward = f.heading(map, flow);
    if (isZero(f.forward)) f.forward = X;
    f.speed = Math.max(dot(mean((r) => r.velocity), f.forward), 0);
    return f;
  }

  /** Slots may have been walled up, or opened */
  mapChanged() {
    this.requireRecompute ||= this.arrived;
  }

  frame(formation) {
    return new Frame(
      formation, this.anchor, this.forward, this.velocity, this.desiredSpacing,
      this.dimensions[0], this.dimensions[1],
    );
  }

  /**
   * Moves the block by one tick. Returns `[entity, slot | null]` for the units
   * whose slot changed. `onwards` is set when another order follows
   */
  update(map, flow, mapSize, recruits, onwards, tick) {
    this.requireRecompute ||=
      recruits.length !== this.members.length ||
      recruits.some((r, i) => r.entity !== this.members[i]);
    const first = this.members.length === 0;
    const mayRecompute = first || tick >= this.recomputed + RECOMPUTE_TICKS;

    if (first) this.measure(recruits);
    const before = this.anchor;
    const wasThere = this.arrived;
    this.march(map, flow, recruits, onwards, mayRecompute);
    this.anchor = this.fit(mapSize);
    if (this.arrived && !wasThere) {
      // the last layout: from now on a slot inside a wall is no use
      this.requireRecompute ||= recruits.some(
        (r) => r.slot === null || !this.isFree(map, r.radius, r.slot),
      );
    }

    let changed = [];
    if (this.requireRecompute && mayRecompute) {
      this.recomputed = tick;
      this.requireRecompute = false;
      changed = this.assign(map, mapSize, recruits);
    } else if (tick % TRADE_TICKS === 0) {
      changed = this.trade(recruits);
    }

    // a reshaped block may jump, which nobody should try to keep up with
    this.velocity = clampLengthMax(divide(sub(this.anchor, before), TICK_DT), this.desiredVelocity);
    return changed;
  }

  /** Size and speed that suit everyone */
  measure(recruits) {
    let radius = 0;
    let slowest = recruits.length ? recruits[0].maxSpeed : 0;
    for (const r of recruits) {
      radius = Math.max(radius, r.radius);
      slowest = Math.min(slowest, r.maxSpeed);
    }
    this.desiredSpacing = mul(s(2), radius) + SLOT_GAP;
    this.desiredVelocity = mul(slowest, MARCH_SPEED);
    this.desiredAcceleration = div(this.desiredVelocity, SPEED_UP_TIME);

    // the smallest rectangle that is wide enough and holds everyone
    const count = recruits.length;
    const files = Math.min(Math.max(isqrt(count * WIDTH_TO_DEPTH), 1), Math.max(count, 1));
    this.block = [Math.max(Math.ceil(count / files), 1), files];
    this.dimensions = [...this.block];
  }

  /** Unit vector from the centre along the path, or zero if there is none */
  heading(map, flow) {
    const close = mul(s(4), TILE_SIZE);
    if (flow.reached(map, this.center, close)) {
      return normalizeOrZero(sub(this.goal, this.center));
    }
    return normalizeOrZero(flow.steer(this.center, ONE));
  }

  march(map, flow, recruits, onwards, mayRecompute) {
    // walls can move the goal, or leave the centre where nobody gets to
    this.goal = flow.goal;
    this.arrived &&= equals(this.center, this.goal);
    if (this.arrived) {
      this.speed = 0;
      return;
    }
    if (!flow.reaches(this.center)) {
      const center = this.nearest(recruits, (p) => flow.reaches(p));
      if (center === null) {
        this.speed = 0;
        return;
      }
      this.center = center;
    }

    const heading = this.heading(map, flow);
    // Infinity when out of sight
    const left = map.canSee(this.center, this.goal) ? distance(this.center, this.goal) : Infinity;
    // the last steps say little about where the block should face
    if (left > TILE_SIZE) this.face(heading, mayRecompute);

    let target = mul(this.desiredVelocity, this.pace(recruits));
    if (!onwards && left < Infinity) {
      // v^2 = 2 a s, and enough to get there at all
      const braking = sqrt(mul(mul(s(2), this.desiredAcceleration), left));
      target = Math.min(target, Math.max(braking, ONE));
    }
    const change = mul(this.desiredAcceleration, TICK_DT);
    this.speed = Math.min(
      Math.min(this.speed, this.desiredVelocity) + change,
      Math.max(target, this.speed - change),
    );

    const step = mul(this.speed, TICK_DT);
    const close = onwards ? TILE_SIZE : 0;
    if (left <= Math.max(step, close)) {
      this.center = this.goal;
      this.arrived = true;
    } else {
      this.center = map.collide(add(this.center, scale(heading, step)), CENTER_RADIUS);
    }
  }

  /**
   * Turns no faster than the ends of the block can follow, unless the turn is
   * so sharp that everyone is better off with a new slot
   */
  face(heading, mayRecompute) {
    if (isZero(heading)) return;
    if (mayRecompute && dot(this.forward, heading) < RESHUFFLE_COS) {
      this.forward = heading;
      this.requireRecompute = true;
      return;
    }
    const size = this.blockSize();
    const reach = Math.max(length(divide(size, s(2))), TILE_SIZE);
    const turn = div(mul(this.desiredVelocity, TICK_DT), reach);
    // sideways, as straight towards an opposite heading would go through zero
    const side = perp(this.forward);
    const off = dot(heading, side);
    let turned;
    if (dot(this.forward, heading) > 0 && Math.abs(off) <= turn) turned = heading;
    else if (off < 0) turned = sub(this.forward, scale(side, turn));
    else turned = add(this.forward, scale(side, turn));
    this.forward = normalizeOrZero(turned);
  }

  /** Share of the marching speed that lets the members keep up */
  pace(recruits) {
    const limit = mul(MAX_LAG, this.desiredSpacing);
    let behind = 0;
    let count = 0;
    for (const recruit of recruits) {
      if (recruit.slot === null) continue;
      const slot = add(this.anchor, this.desiredPosition(recruit.slot));
      // someone ahead of its slot does not need waiting for, and one lost
      // straggler should not weigh as much as a whole rank
      behind += clampScalar(dot(sub(slot, recruit.position), this.forward), 0, limit);
      count++;
    }
    if (count === 0) return ONE;
    const lag = div(div(behind, count * ONE), Math.max(limit, ONE));
    return Math.max(ONE - lag, MIN_PACE);
  }

  /** Position of the usable recruit closest to the centre, ties by entity */
  nearest(recruits, usable) {
    let best = null;
    let bestDistance = 0;
    for (const r of recruits) {
      if (!usable(r.position)) continue;
      const d = distanceSquared(r.position, this.center);
      if (best === null || d < bestDistance || (d === bestDistance && r.entity < best.entity)) {
        best = r;
        bestDistance = d;
      }
    }
    return best === null ? null : best.position;
  }

  /** Where the centre of the block goes to keep it on the map */
  fit(mapSize) {
    const half = divide(this.blockSize(), s(2));
    const f = abs(this.forward);
    const side = abs(perp(this.forward));
    const reach = add(scale(f, half.x), scale(side, half.y));
    const axis = (at, r, size) =>
      mul(s(2), r) >= size ? div(size, s(2)) : clampScalar(at, r, size - r);
    return vec2(axis(this.center.x, reach.x, mapSize.x), axis(this.center.y, reach.y, mapSize.y));
  }

  blockSize() {
    return vec2(this.block[0] * this.desiredSpacing, this.block[1] * this.desiredSpacing);
  }

  /** Position relative to formation center */
  desiredPosition(member) {
    return lattice(
      this.dimensions[0], this.dimensions[1], this.desiredSpacing, this.forward, member,
    );
  }

  /** Whether a unit can stand in a slot and get there from the goal */
  isFree(map, radius, slot) {
    const at = add(this.anchor, this.desiredPosition(slot));
    const size = map.tiles.worldBounds();
    return (
      at.x >= radius &&
      at.y >= radius &&
      at.x <= size.x - radius &&
      at.y <= size.y - radius &&
      map.canSee(this.center, at) &&
      equals(map.collide(at, radius), at)
    );
  }

  /**
   * Gives out slots in the order the units stand in, so that paths hardly cross.
   * Whoever is left out gathers at the goal like an ordinary group
   */
  assign(map, mapSize, recruits) {
    this.measure(recruits);
    this.anchor = this.fit(mapSize);
    this.members = recruits.map((r) => r.entity);
    const slots = this.chooseSlots(map, recruits);

    const side = perp(this.forward);
    const units = recruits.map((r) => ({
      ahead: dot(r.position, this.forward),
      across: dot(r.position, side),
      entity: r.entity,
    }));
    units.sort((a, b) => a.ahead - b.ahead || a.entity - b.entity);

    const files = this.dimensions[1];
    const assigned = [];
    let taken = 0;
    for (let i = 0; i < slots.length; ) {
      let j = i + 1;
      while (j < slots.length && Math.floor(slots[j] / files) === Math.floor(slots[i] / files)) j++;
      const here = units.slice(taken, taken + (j - i));
      here.sort((a, b) => a.across - b.across || a.entity - b.entity);
      for (let k = 0; k < here.length; k++) assigned.push([here[k].entity, slots[i + k]]);
      taken += here.length;
      i = j;
    }
    for (let k = taken; k < units.length; k++) assigned.push([units[k].entity, null]);
    return assigned;
  }

  /**
   * Lets a unit that cannot get past its neighbours swap slots with one of them,
   * whenever that shortens their way in total
   */
  trade(recruits) {
    const slots = recruits.map((r) => r.slot);
    const holders = new Array(this.dimensions[0] * this.dimensions[1]).fill(null);
    for (let i = 0; i < slots.length; i++) {
      if (slots[i] !== null) holders[slots[i]] = i;
    }
    // squared, as that prefers two short ways to a long one
    const cost = (unit, slot) =>
      distanceSquared(add(this.anchor, this.desiredPosition(slot)), recruits[unit].position);

    const near = div(this.desiredSpacing, s(4));
    for (let unit = 0; unit < recruits.length; unit++) {
      if (slots[unit] === null) continue;
      const own0 = slots[unit];
      const recruit = recruits[unit];
      // most are simply on their way, and trying them all is expensive
      const stuck = mul(recruit.maxSpeed, STUCK_FRACTION);
      const gaining = sub(recruit.velocity, this.velocity);
      if (lengthSquared(gaining) > mul(stuck, stuck)) continue;
      const position = recruit.position;
      const off = sub(add(this.anchor, this.desiredPosition(own0)), position);
      if (lengthSquared(off) <= mul(near, near)) continue;
      for (const wanted of this.slotsAround(position)) {
        const own = slots[unit];
        const other = holders[wanted];
        if (own === null || other === null) continue;
        const now = cost(unit, own) + cost(other, wanted);
        // always less than before, so it cannot go back and forth
        if (cost(unit, wanted) + cost(other, own) < now) {
          [slots[unit], slots[other]] = [slots[other], slots[unit]];
          [holders[own], holders[wanted]] = [holders[wanted], holders[own]];
        }
      }
    }

    const changed = [];
    for (let i = 0; i < recruits.length; i++) {
      if (recruits[i].slot !== slots[i]) changed.push([recruits[i].entity, slots[i]]);
    }
    return changed;
  }

  /** The slot a position falls into and its neighbours, as far as they exist */
  slotsAround(position) {
    const fromCenter = sub(position, this.anchor);
    const index = (along, count) => {
      const half = div(count * ONE, s(2));
      const i = floorScalar(div(along, this.desiredSpacing) + half) / ONE;
      const found = [];
      for (let k = i - 1; k <= i + 1; k++) if (k >= 0 && k < count) found.push(k);
      return found;
    };
    const [ranks, files] = this.dimensions;
    const across = index(dot(fromCenter, perp(this.forward)), files);
    const around = [];
    for (const x of index(dot(fromCenter, this.forward), ranks)) {
      for (const y of across) around.push(x * files + y);
    }
    return around;
  }

  /**
   * One slot for each recruit, or fewer if there is no room, in ascending
   * order. On the march the block keeps its shape and walls are walked around.
   * Once arrived, slots nobody could use are replaced by others in rings
   */
  chooseSlots(map, recruits) {
    const count = recruits.length;
    let radius = 0;
    for (const r of recruits) radius = Math.max(radius, r.radius);
    const [ranks, files] = this.block;

    // front to rear and from the middle out: a short rank is the last and centred
    const chosen = [];
    for (let x = ranks - 1; x >= 0; x--) {
      const rank = Array.from({ length: files }, (_, i) => i);
      rank.sort((a, b) => Math.abs(2 * a + 1 - files) - Math.abs(2 * b + 1 - files));
      for (const y of rank) {
        const slot = x * files + y;
        if (chosen.length < count && (!this.arrived || this.isFree(map, radius, slot))) {
          chosen.push(slot);
        }
      }
    }

    let rings = 0;
    while (chosen.length < count && rings < ranks + files + 8) {
      rings++;
      // a ring moves every number, but no slot
      const old = this.dimensions[1];
      this.dimensions = [ranks + 2 * rings, files + 2 * rings];
      const [outerRanks, outerFiles] = this.dimensions;
      for (let i = 0; i < chosen.length; i++) {
        chosen[i] = (Math.floor(chosen[i] / old) + 1) * outerFiles + (chosen[i] % old) + 1;
      }
      for (let x = 0; x < outerRanks; x++) {
        const edge = x === 0 || x === outerRanks - 1;
        for (let y = 0; y < outerFiles; y += edge ? 1 : outerFiles - 1) {
          const slot = x * outerFiles + y;
          if (chosen.length < count && this.isFree(map, radius, slot)) chosen.push(slot);
        }
      }
    }
    chosen.sort((a, b) => a - b);
    return chosen;
  }

  hashState(hash) {
    for (const v of [this.goal, this.forward, this.center, this.anchor, this.velocity]) {
      hash.vec2(v);
    }
    hash.int(this.speed);
    hash.int(this.desiredVelocity);
    hash.int(this.desiredAcceleration);
    hash.int(this.desiredSpacing);
    for (const count of [...this.dimensions, ...this.block, this.recomputed, this.members.length]) {
      hash.int(count);
    }
    for (const member of this.members) hash.entity(member);
    hash.bool(this.requireRecompute);
    hash.bool(this.arrived);
  }
}
