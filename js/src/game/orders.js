import { s, mul, div, sqrt, inWorldRange, distanceSquared, vec2, min, max } from '../sim_math.js';
import { TILE_SIZE } from '../map.js';
import { Kind, newTasks } from './world.js';

/**
 * A unit has arrived within this times the square root of the group size,
 * counted in units of `PACKING_RADIUS`
 */
const ARRIVAL_PACKING = s(2.5);
/** Others count by their area relative to a unit of this radius */
const PACKING_RADIUS = s(1.6);

export const orderMethods = {
  /** Sends units to `destination`, after their current tasks if `append` */
  order(units, destination, append = false, attack = false) {
    this.issue(units, destination, append, attack, false);
  },

  /** Like `order`, but the units march and arrive as one block */
  orderInFormation(units, destination, append = false, attack = false) {
    this.issue(units, destination, append, attack, true);
  },

  issue(units, destination, append, attack, formation) {
    if (!inWorldRange(destination)) throw new Error('order outside supported world range');
    const w = this.entities;
    const ids = [...new Set(units)]
      .sort((a, b) => a - b)
      .map((unit) => w.id(unit))
      .filter((id) => id >= 0 && w.kind[id] === Kind.Unit);
    if (ids.length === 0) return;

    const order = this.nextOrder++;
    let area = 0;
    for (const id of ids) area += mul(w.radius[id], w.radius[id]);
    // exactly the number of units if they all have that radius
    const size = div(area, mul(PACKING_RADIUS, PACKING_RADIUS));
    const arrivalRadius = Math.max(mul(ARRIVAL_PACKING, sqrt(size)), TILE_SIZE);
    this.orders.set(order, { destination, arrivalRadius, attack, formation });
    this.pending.push(order);

    for (const id of ids) {
      const tasks = w.tasks[id];
      if (!append) tasks.queue.length = 0;
      tasks.queue.push(order);
    }
  },

  /** Stops units and forgets everything queued for them */
  clearOrders(units) {
    const w = this.entities;
    for (const unit of units) {
      const id = w.id(unit);
      if (id >= 0 && w.kind[id] === Kind.Unit) w.tasks[id] = newTasks();
    }
  },

  setTask(destination, team) {
    this.order(this.teamUnits(team), destination);
  },

  unsetTask(team) {
    this.clearOrders(this.teamUnits(team));
  },

  teamUnits(team) {
    const w = this.entities;
    const units = [];
    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] === Kind.Unit && w.team[id] === team) units.push(w.key(id));
    }
    return units;
  },

  /** The team's unit closest to `position`, no further than its radius or `reach`, or null */
  unitAt(team, position, reach) {
    const w = this.entities;
    let best = null;
    let bestDistance = 0;
    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] !== Kind.Unit || w.team[id] !== team) continue;
      const d = distanceSquared(vec2(w.px[id], w.py[id]), position);
      const r = Math.max(w.radius[id], reach);
      // ascending ids, so a tie keeps the lower entity
      if (d <= mul(r, r) && (best === null || d < bestDistance)) {
        best = w.key(id);
        bestDistance = d;
      }
    }
    return best;
  },

  /** The team's units inside the box spanned by two corners */
  unitsIn(team, a, b) {
    const lo = min(a, b);
    const hi = max(a, b);
    const w = this.entities;
    const units = [];
    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] !== Kind.Unit || w.team[id] !== team) continue;
      const x = w.px[id];
      const y = w.py[id];
      if (x >= lo.x && y >= lo.y && x <= hi.x && y <= hi.y) units.push(w.key(id));
    }
    return units;
  },

  /** Drops orders no unit refers to, and returns the ones being carried out */
  sweepOrders() {
    const w = this.entities;
    const used = new Set();
    const active = new Set();
    for (let id = 0; id < w.length; id++) {
      const tasks = w.tasks[id];
      if (!tasks) continue;
      if (tasks.following !== null) used.add(tasks.following);
      for (const order of tasks.queue) used.add(order);
      if (tasks.queue.length > 0) active.add(tasks.queue[0]);
    }

    for (const order of this.orders.keys()) if (!used.has(order)) this.orders.delete(order);
    for (const order of this.flows.keys()) if (!used.has(order)) this.flows.delete(order);
    this.pending = this.pending.filter((order) => used.has(order));

    return [...active].sort((a, b) => a - b);
  },

  /** Moves units on to newly built fields, and to their next task once they arrive */
  advanceTasks() {
    // a block arrives as a whole, wherever its members are at that moment
    const blocks = this.arrivedFormations();
    const { flows, orders, map } = this;
    const w = this.entities;
    const reached = (order, id) =>
      orders.get(order).formation
        ? blocks.has(order)
        : flows.get(order).reached(map, vec2(w.px[id], w.py[id]), orders.get(order).arrivalRadius);

    for (let id = 0; id < w.length; id++) {
      const tasks = w.tasks[id];
      if (!tasks || tasks.queue.length === 0) continue;
      const current = tasks.queue[0];
      if (!flows.has(current)) continue;
      tasks.following = current;

      if (tasks.queue.length === 1) {
        if (tasks.arrived !== current && reached(current, id)) tasks.arrived = current;
        continue;
      }

      const next = tasks.queue[1];
      if (flows.has(next) && reached(current, id)) {
        tasks.queue.shift();
        tasks.following = next;
      }
    }
  },
};
