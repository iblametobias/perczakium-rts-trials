import {
  ONE, s, mul, div, sqrt, dot2, lengthSquared2, length2, clampScalar, vec2,
} from '../sim_math.js';
import { SpatialIndex } from '../spatial_index.js';
import { SLOT_GAP } from '../formation.js';
import { Kind, Movement } from './world.js';
import { UNIT_STATS } from './units.js';

export const GRID_CELL_SIZE = s(8);

const COLLISION_ITERATIONS = 4;
const MAX_SOLVER_DRIFT = s(2);

const TASK_PRIORITY = ONE;

const BLOCK_REACH = s(2);
const BLOCK_CONE = s(0.5);
const BLOCK_SPEED_FRACTION = s(0.8);
const BLOCKED_BACKOFF = s(0.2);

const ARRIVAL_RADIUS = s(128);

const AVOID_PRIORITY = s(3);
const AVOID_PREDICTION_TIME = s(0.5);
const AVOID_MARGIN = s(0.8);
const AVOID_VIEW_RANGE = s(8);
/** A heavier neighbour pushes a unit's course at most this many times harder */
const AVOID_MAX_MASS_RATIO = s(2);
const MIN_REL_SPEED_SQUARED = s(1e-3);

// touching pairs have to be in neighbouring cells, whatever the two types
for (const { radius } of Object.values(UNIT_STATS)) {
  if (GRID_CELL_SIZE < 2 * radius + 2 * MAX_SOLVER_DRIFT) throw new Error('unit too large');
}
// units side by side in a formation must not push each other out of their slots
if (SLOT_GAP <= AVOID_MARGIN) throw new Error('formation slots too close');

/**
 * Snapshot of all units in grid order: cell by cell, by entity within a cell.
 * That order fixes neighbour traversal and collision pair order
 */
export class Bodies {
  constructor(mapSize) {
    this.index = new SpatialIndex(mapSize, GRID_CELL_SIZE);
    this.count = 0;
    this.grow(64);
    this.pairs = [];
  }

  grow(capacity) {
    this.ids = new Int32Array(capacity);
    this.unsortedX = new Float64Array(capacity);
    this.unsortedY = new Float64Array(capacity);
    for (const name of ['id', 'x', 'y', 'vx', 'vy', 'radius', 'mass', 'homeX', 'homeY']) {
      this[name] = new Float64Array(capacity);
    }
  }

  rebuild(w) {
    if (this.ids.length < w.length) this.grow(w.length * 2);
    let n = 0;
    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] !== Kind.Unit) continue;
      this.ids[n] = id;
      this.unsortedX[n] = w.px[id];
      this.unsortedY[n] = w.py[id];
      n++;
    }
    this.count = n;
    this.index.rebuild(this.unsortedX, this.unsortedY, n);
    const { order } = this.index;
    for (let slot = 0; slot < n; slot++) {
      const id = this.ids[order[slot]];
      this.id[slot] = id;
      this.x[slot] = this.homeX[slot] = w.px[id];
      this.y[slot] = this.homeY[slot] = w.py[id];
      this.vx[slot] = w.vx[id];
      this.vy[slot] = w.vy[id];
      this.radius[slot] = w.radius[id];
      this.mass[slot] = w.mass[id];
    }
  }
}

/** Result of `avoidance` */
const avoided = { x: 0, y: 0, blockers: 0 };

function avoidance(bodies, self, px, py, vx, vy, radius, mass, taskX, taskY, maxSpeed) {
  let sumX = 0;
  let sumY = 0;
  let blockers = 0;
  const { index, x, y } = bodies;
  const x0 = index.cellX(px - AVOID_VIEW_RANGE);
  const x1 = index.cellX(px + AVOID_VIEW_RANGE);
  const y1 = index.cellY(py + AVOID_VIEW_RANGE);
  const view2 = mul(AVOID_VIEW_RANGE, AVOID_VIEW_RANGE);

  for (let cy = index.cellY(py - AVOID_VIEW_RANGE); cy <= y1; cy++) {
    const end = index.start[cy * index.cols + x1 + 1];
    for (let o = index.start[cy * index.cols + x0]; o < end; o++) {
      const relX = x[o] - px;
      const relY = y[o] - py;
      // far outside on one axis: no need to multiply
      if (relX > AVOID_VIEW_RANGE || relX < -AVOID_VIEW_RANGE) continue;
      if (relY > AVOID_VIEW_RANGE || relY < -AVOID_VIEW_RANGE) continue;
      const distSq = lengthSquared2(relX, relY);
      if (distSq > view2 || bodies.id[o] === self) continue;

      const otherRadius = bodies.radius[o];
      const reach = mul(BLOCK_REACH, radius + otherRadius);
      if (
        distSq < mul(reach, reach) &&
        dot2(bodies.vx[o], bodies.vy[o], taskX, taskY) < mul(BLOCK_SPEED_FRACTION, maxSpeed) &&
        dot2(relX, relY, taskX, taskY) > mul(BLOCK_CONE, sqrt(distSq))
      ) {
        blockers++;
      }

      const relVx = bodies.vx[o] - vx;
      const relVy = bodies.vy[o] - vy;
      const relSpeedSq = lengthSquared2(relVx, relVy);

      const t =
        relSpeedSq > MIN_REL_SPEED_SQUARED
          ? clampScalar(div(-dot2(relX, relY, relVx, relVy), relSpeedSq), 0, AVOID_PREDICTION_TIME)
          : 0;

      const safe = radius + otherRadius + AVOID_MARGIN;
      const futureX = relX + mul(relVx, t);
      const futureY = relY + mul(relVy, t);
      if (lengthSquared2(futureX, futureY) > mul(safe, safe)) continue;
      const futureDist = length2(futureX, futureY);

      if (futureDist < safe) {
        const strength = div(
          mul(ONE - div(futureDist, safe), Math.min(bodies.mass[o], mul(mass, AVOID_MAX_MASS_RATIO))),
          mass,
        );
        if (futureX !== 0 || futureY !== 0) {
          sumX -= mul(div(futureX, futureDist), strength);
          sumY -= mul(div(futureY, futureDist), strength);
        }
      }
    }
  }

  // clamp the length to 1
  if (lengthSquared2(sumX, sumY) >= ONE) {
    const l = length2(sumX, sumY);
    if (l > ONE) {
      sumX = div(sumX, l);
      sumY = div(sumY, l);
    }
  }
  avoided.x = sumX;
  avoided.y = sumY;
  avoided.blockers = blockers;
}

export const physicsMethods = {
  storePreviousPositions() {
    const w = this.entities;
    w.prevX.set(w.px);
    w.prevY.set(w.py);
  },

  steerAndIntegrate(dt) {
    const { flows, frames, map, bodies } = this;
    const w = this.entities;

    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] !== Kind.Unit) continue;
      const tasks = w.tasks[id];
      const px = w.px[id];
      const py = w.py[id];
      const vx = w.vx[id];
      const vy = w.vy[id];
      const mass = w.mass[id];
      const thrust = w.thrust[id];
      const drag = w.drag[id];
      const maxSpeed = div(thrust, drag);
      const movement = w.movement[id];

      let slot = null;
      if (movement === Movement.Follow && w.formation[id] !== 0) {
        const to = frames.get(w.formation[id])?.velocityToSlot(map, w.slot[id], vec2(px, py));
        if (to) {
          let tx = div(to.velocity.x, maxSpeed);
          let ty = div(to.velocity.y, maxSpeed);
          if (lengthSquared2(tx, ty) >= ONE) {
            const l = length2(tx, ty);
            if (l > ONE) {
              tx = div(tx, l);
              ty = div(ty, l);
            }
          }
          slot = { x: tx, y: ty, inPlace: to.inPlace };
        }
      }

      let taskX = 0;
      let taskY = 0;
      if (movement === Movement.Chase) {
        taskX = w.chaseX[id];
        taskY = w.chaseY[id];
      } else if (movement === Movement.Follow) {
        if (slot) {
          taskX = slot.x;
          taskY = slot.y;
        } else if (tasks.following !== null) {
          const flow = flows.get(tasks.following);
          if (flow) {
            // no slowing down for a waypoint the unit is about to leave
            const onwards = tasks.queue.length > 1 && flows.has(tasks.queue[1]);
            const wanted = flow.steer(vec2(px, py), onwards ? ONE : ARRIVAL_RADIUS);
            taskX = wanted.x;
            taskY = wanted.y;
          }
        }
      }

      // others go around a unit in its place. If everyone gave way to every
      // twitch of a neighbour, a block would never settle
      avoided.x = avoided.y = avoided.blockers = 0;
      if (!slot?.inPlace) {
        // the rank in front marches slowly on purpose, it does not block
        let dirX = 0;
        let dirY = 0;
        if (!slot && (taskX !== 0 || taskY !== 0)) {
          const l = length2(taskX, taskY);
          dirX = div(taskX, l);
          dirY = div(taskY, l);
        }
        avoidance(bodies, id, px, py, vx, vy, w.radius[id], mass, dirX, dirY, maxSpeed);
      }

      const backoff = ONE + mul(BLOCKED_BACKOFF, avoided.blockers * ONE);
      taskX = div(taskX, backoff);
      taskY = div(taskY, backoff);

      let steerX = mul(taskX, TASK_PRIORITY) + mul(avoided.x, AVOID_PRIORITY);
      let steerY = mul(taskY, TASK_PRIORITY) + mul(avoided.y, AVOID_PRIORITY);
      if (lengthSquared2(steerX, steerY) >= ONE) {
        const l = length2(steerX, steerY);
        if (l > ONE) {
          steerX = div(steerX, l);
          steerY = div(steerY, l);
        }
      }
      const forceX = mul(steerX, thrust) - mul(vx, drag);
      const forceY = mul(steerY, thrust) - mul(vy, drag);

      const newVx = vx + mul(div(forceX, mass), dt);
      const newVy = vy + mul(div(forceY, mass), dt);
      w.vx[id] = newVx;
      w.vy[id] = newVy;
      w.px[id] = px + mul(newVx, dt);
      w.py[id] = py + mul(newVy, dt);
    }
  },

  resolveCollisions() {
    const bodies = this.bodies;
    const { x, y, vx, vy, radius, mass, homeX, homeY, pairs } = bodies;
    const { map, mapBorder } = this;
    pairs.length = 0;
    const margin = mul(s(2), MAX_SOLVER_DRIFT);
    bodies.index.forEachPair((i, j) => {
      const reach = radius[i] + radius[j] + margin;
      const dx = x[i] - x[j];
      const dy = y[i] - y[j];
      if (dx >= reach || -dx >= reach || dy >= reach || -dy >= reach) return;
      if (lengthSquared2(dx, dy) < mul(reach, reach)) pairs.push(i, j);
    });

    for (let iteration = 0; iteration < COLLISION_ITERATIONS; iteration++) {
      for (let p = 0; p < pairs.length; p += 2) {
        const a = pairs[p];
        const b = pairs[p + 1];
        const dx = x[a] - x[b];
        const dy = y[a] - y[b];
        const min = radius[a] + radius[b];
        if (dx >= min || -dx >= min || dy >= min || -dy >= min) continue;
        if (lengthSquared2(dx, dy) >= mul(min, min)) continue;

        const d = length2(dx, dy);
        const nx = d > 0 ? div(dx, d) : ONE;
        const ny = d > 0 ? div(dy, d) : 0;
        const wa = div(mass[b], mass[a] + mass[b]);
        const wb = ONE - wa;
        const pen = min - d;

        x[a] += mul(mul(nx, pen), wa);
        y[a] += mul(mul(ny, pen), wa);
        x[b] -= mul(mul(nx, pen), wb);
        y[b] -= mul(mul(ny, pen), wb);

        const closing = dot2(vx[a] - vx[b], vy[a] - vy[b], nx, ny);
        if (closing < 0) {
          vx[a] -= mul(mul(nx, closing), wa);
          vy[a] -= mul(mul(ny, closing), wa);
          vx[b] += mul(mul(nx, closing), wb);
          vy[b] += mul(mul(ny, closing), wb);
        }
      }

      for (let i = 0; i < bodies.count; i++) {
        let dx = x[i] - homeX[i];
        let dy = y[i] - homeY[i];
        if (lengthSquared2(dx, dy) >= mul(MAX_SOLVER_DRIFT, MAX_SOLVER_DRIFT)) {
          const l = length2(dx, dy);
          if (l > MAX_SOLVER_DRIFT) {
            dx = mul(div(dx, l), MAX_SOLVER_DRIFT);
            dy = mul(div(dy, l), MAX_SOLVER_DRIFT);
          }
        }
        const r = radius[i];
        const free = map.collide(vec2(homeX[i] + dx, homeY[i] + dy), r);
        x[i] = clampScalar(free.x, r, mapBorder.x - r);
        y[i] = clampScalar(free.y, r, mapBorder.y - r);
      }
    }

    const w = this.entities;
    for (let i = 0; i < bodies.count; i++) {
      const id = bodies.id[i];
      w.px[id] = x[i];
      w.py[id] = y[i];
      w.vx[id] = vx[i];
      w.vy[id] = vy[i];
    }
  },

  clampToMap() {
    const { map, mapBorder } = this;
    const w = this.entities;
    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] !== Kind.Unit) continue;
      const r = w.radius[id];
      const position = vec2(w.px[id], w.py[id]);
      const free = map.collide(position, r);

      // drop the velocity pointing into the wall, so units slide along it
      if (free !== position) {
        let nx = free.x - position.x;
        let ny = free.y - position.y;
        if (nx !== 0 || ny !== 0) {
          const l = length2(nx, ny);
          nx = div(nx, l);
          ny = div(ny, l);
          const into = Math.min(dot2(w.vx[id], w.vy[id], nx, ny), 0);
          w.vx[id] -= mul(nx, into);
          w.vy[id] -= mul(ny, into);
        }
      }

      w.px[id] = clampScalar(free.x, r, mapBorder.x - r);
      w.py[id] = clampScalar(free.y, r, mapBorder.y - r);
    }
  },

  rebuildSpatialGrid() {
    this.bodies.rebuild(this.entities);
  },
};
