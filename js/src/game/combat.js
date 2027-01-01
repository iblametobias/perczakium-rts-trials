import { ONE, s, mul, lengthSquared2, gridDimensions, length2, div, vec2 } from '../sim_math.js';
import { SpatialIndex } from '../spatial_index.js';
import { Kind, Movement, entityId } from './world.js';

/** A unit looks for a closer target once in this many ticks, staggered by entity id */
const REACQUIRE_TICKS = 4;
const TARGET_CELL_SIZE = s(16);
/** Coarse cells that tell whether there is anyone to look for at all */
const PRESENCE_CELL_SIZE = s(32);

const Stance = Object.freeze({
  /** On a plain move: enemies are ignored */
  Marching: 0,
  /** Attack-move: notice, chase and shoot, also once at the destination */
  Engaging: 1,
  /** Nothing to do: shoot whoever is in range, never chase */
  Idle: 2,
});

function stance(tasks, orders) {
  if (tasks.queue.length === 0) return Stance.Idle;
  const order = tasks.queue[0];
  if (orders.get(order).attack) return Stance.Engaging;
  return tasks.queue.length === 1 && tasks.arrived === order ? Stance.Idle : Stance.Marching;
}

const EMPTY = 0;
const MIXED = -1;

/** Everyone who can be shot, as they stood at the start of the combat phase */
export class Targets {
  constructor(mapSize) {
    this.index = new SpatialIndex(mapSize, TARGET_CELL_SIZE);
    this.mapSize = mapSize;
    this.x = [];
    this.y = [];
    this.radius = [];
    this.team = [];
    this.entity = [];
    /** Entity id -> one past its place in the arrays above, 0 for none */
    this.slots = new Int32Array(0);
    this.presenceSize = gridDimensions(mapSize, PRESENCE_CELL_SIZE);
    this.presence = new Float64Array(this.presenceSize.x * this.presenceSize.y);
    this.maxRadius = 0;
  }

  rebuild(w) {
    this.presence.fill(EMPTY);
    this.maxRadius = 0;
    const { x, y, radius, team, entity } = this;
    x.length = y.length = radius.length = team.length = entity.length = 0;
    this.slots = new Int32Array(w.length);

    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] !== Kind.Unit || w.team[id] === 0 || w.health[id] === 0) continue;
      const i = x.length;
      x.push(w.px[id]);
      y.push(w.py[id]);
      radius.push(w.radius[id]);
      team.push(w.team[id]);
      entity.push(w.key(id));
      this.slots[id] = i + 1;

      this.maxRadius = Math.max(this.maxRadius, w.radius[id]);
      const cell = this.cellY(w.py[id]) * this.presenceSize.x + this.cellX(w.px[id]);
      const there = this.presence[cell];
      if (there === EMPTY) this.presence[cell] = w.team[id];
      else if (there !== w.team[id]) this.presence[cell] = MIXED;
    }

    this.index.rebuild(x, y, x.length);
  }

  /** Index of a target by entity, or -1 */
  get(entity) {
    const id = entityId(entity);
    const i = (id < this.slots.length ? this.slots[id] : 0) - 1;
    // ids are reused with a new generation
    return i >= 0 && this.entity[i] === entity ? i : -1;
  }

  cellX(x) {
    return Math.min(Math.max(Math.floor(x / PRESENCE_CELL_SIZE), 0), this.presenceSize.x - 1);
  }
  cellY(y) {
    return Math.min(Math.max(Math.floor(y / PRESENCE_CELL_SIZE), 0), this.presenceSize.y - 1);
  }

  enemiesNear(team, px, py, reach) {
    const x0 = this.cellX(px - reach);
    const x1 = this.cellX(px + reach);
    const y1 = this.cellY(py + reach);
    for (let y = this.cellY(py - reach); y <= y1; y++) {
      for (let x = x0; x <= x1; x++) {
        const there = this.presence[y * this.presenceSize.x + x];
        if (there !== EMPTY && there !== team) return true;
      }
    }
    return false;
  }

  /** The closest visible enemy whose edge is within `reach`, ties by entity; -1 for none */
  nearest(map, team, px, py, radius, reach) {
    const scan = reach + radius + this.maxRadius;
    if (!this.enemiesNear(team, px, py, scan)) return -1;

    const { index } = this;
    const x0 = index.cellX(px - scan);
    const x1 = index.cellX(px + scan);
    const y1 = index.cellY(py + scan);
    const scan2 = mul(scan, scan);
    let best = -1;
    let bestDistance = 0;
    for (let y = index.cellY(py - scan); y <= y1; y++) {
      const end = index.start[y * index.cols + x1 + 1];
      for (let slot = index.start[y * index.cols + x0]; slot < end; slot++) {
        const i = index.order[slot];
        if (this.team[i] === team) continue;
        const d = lengthSquared2(px - this.x[i], py - this.y[i]);
        if (d > scan2) continue;
        const closer =
          best < 0 || d < bestDistance || (d === bestDistance && this.entity[i] < this.entity[best]);
        if (!closer) continue;
        const touch = reach + radius + this.radius[i];
        if (d <= mul(touch, touch) && map.canSee(vec2(px, py), vec2(this.x[i], this.y[i]))) {
          best = i;
          bestDistance = d;
        }
      }
    }
    return best;
  }
}

export const combatMethods = {
  /**
   * Picks targets and shoots. Every shot is decided from the same state and
   * applied afterwards, so entity order does not matter
   */
  combat() {
    const { orders, targets, map, tick } = this;
    const w = this.entities;

    // a march with no one allowed to shoot costs next to nothing
    let anyone = false;
    for (let id = 0; id < w.length && !anyone; id++) {
      if (w.kind[id] === Kind.Unit) anyone = stance(w.tasks[id], orders) !== Stance.Marching;
    }
    if (anyone) targets.rebuild(w);

    const shots = [];
    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] !== Kind.Unit) continue;
      if (w.wait[id] > 0) w.wait[id]--;
      w.movement[id] = Movement.Follow;

      const mode = stance(w.tasks[id], orders);
      const team = w.team[id];
      if (team === 0 || mode === Stance.Marching) {
        w.target[id] = 0;
        continue;
      }
      const px = w.px[id];
      const py = w.py[id];
      const radius = w.radius[id];
      const range = w.range[id];
      const reach = mode === Stance.Engaging ? Math.max(w.acquireRange[id], range) : range;

      const within = (i, r) => {
        const touch = r + radius + targets.radius[i];
        return lengthSquared2(px - targets.x[i], py - targets.y[i]) <= mul(touch, touch);
      };

      const had = w.target[id] !== 0;
      let target = had ? targets.get(w.target[id]) : -1;
      if (
        target >= 0 &&
        !(
          targets.team[target] !== team &&
          within(target, reach) &&
          map.canSee(vec2(px, py), vec2(targets.x[target], targets.y[target]))
        )
      ) {
        target = -1;
      }
      const lost = had && target < 0;
      if (lost || (id + tick) % REACQUIRE_TICKS === 0) {
        target = targets.nearest(map, team, px, py, radius, reach);
      }
      if (target < 0) {
        w.target[id] = 0;
        continue;
      }
      w.target[id] = targets.entity[target];

      if (within(target, range)) {
        if (mode === Stance.Engaging) w.movement[id] = Movement.Hold;
        if (w.wait[id] === 0) {
          w.wait[id] = w.cooldown[id];
          shots.push(w.target[id], w.damage[id]);
        }
      } else if (mode === Stance.Engaging) {
        w.movement[id] = Movement.Chase;
        const dx = targets.x[target] - px;
        const dy = targets.y[target] - py;
        const l = dx === 0 && dy === 0 ? ONE : length2(dx, dy);
        w.chaseX[id] = div(dx, l);
        w.chaseY[id] = div(dy, l);
      }
    }

    // saturating subtraction gives the same result in any order
    for (let i = 0; i < shots.length; i += 2) {
      const id = w.id(shots[i]);
      if (id >= 0) w.health[id] = Math.max(w.health[id] - shots[i + 1], 0);
    }

    this.despawnDead();
  },

  despawnDead() {
    const w = this.entities;
    // ascending, which fixes the order ids are handed out again
    const dead = [];
    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] === Kind.Unit && w.health[id] === 0) dead.push(w.key(id));
    }
    if (dead.length === 0) return;
    for (const entity of dead) w.despawn(entity);

    const gone = new Set(dead);
    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] === Kind.Unit && gone.has(w.target[id])) {
        w.target[id] = 0;
        w.movement[id] = Movement.Follow;
      }
    }
  },
};
