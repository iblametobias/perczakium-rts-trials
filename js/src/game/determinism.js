// Hash of the logical state at the end of the current tick. Excludes rendering,
// profiling and flow field build progress. The byte layout is that of the Rust
// original, so the two can be compared tick for tick.
import { StateHasher } from '../hash.js';
import { Kind, Movement } from './world.js';

const orderFlags = (attack, formation) => (attack ? 1 : 0) | (formation ? 2 : 0);
const ascending = (map) => [...map.keys()].sort((a, b) => a - b);

function optional(hash, value) {
  if (value === null) {
    hash.u8(0);
  } else {
    hash.u8(1);
    hash.int(value);
  }
}

function entities(hash, keys) {
  hash.int(keys.length);
  for (const key of keys) hash.entity(key);
}

function hashCommand(hash, c) {
  switch (c.type) {
    case 'Order':
      hash.u8(0);
      entities(hash, c.units);
      hash.vec2(c.destination);
      hash.bool(c.append);
      hash.u8(orderFlags(c.attack, c.formation));
      break;
    case 'ClearOrders':
      hash.u8(1);
      entities(hash, c.units);
      break;
    case 'SetTeamTask':
      hash.u8(2);
      hash.entity(c.team);
      hash.vec2(c.destination);
      break;
    case 'ClearTeamTask':
      hash.u8(3);
      hash.entity(c.team);
      break;
    case 'SetTile':
      hash.u8(4);
      hash.vec2(c.position);
      hash.u8(c.tile);
      break;
  }
}

export const determinismMethods = {
  /** A BigInt */
  stateHash() {
    const hash = new StateHasher();
    const w = this.entities;
    hash.int(this.tick);
    hash.vec2(this.mapBorder);
    this.map.hashState(hash);
    hash.bool(this.mapDirty);

    entities(hash, w.all(Kind.Team));

    const units = w.all(Kind.Unit);
    hash.int(units.length);
    for (const unit of units) {
      const id = w.id(unit);
      hash.entity(unit);
      for (const column of [w.px, w.py, w.prevX, w.prevY, w.vx, w.vy, w.mass, w.radius, w.thrust, w.drag]) {
        hash.int(column[id]);
      }
      const tasks = w.tasks[id];
      optional(hash, tasks.following);
      hash.int(tasks.queue.length);
      for (const order of tasks.queue) hash.int(order);
      optional(hash, tasks.arrived);
      hash.u32(w.health[id]);
      hash.u32(w.maxHealth[id]);
      hash.int(w.range[id]);
      hash.int(w.acquireRange[id]);
      hash.u32(w.damage[id]);
      hash.u32(w.cooldown[id]);
      if (w.target[id] === 0) {
        hash.u8(0);
      } else {
        hash.u8(1);
        hash.entity(w.target[id]);
      }
      hash.u32(w.wait[id]);
      hash.u8(w.movement[id]);
      if (w.movement[id] === Movement.Chase) {
        hash.int(w.chaseX[id]);
        hash.int(w.chaseY[id]);
      }
      if (w.team[id] === 0) {
        hash.u8(0);
      } else {
        hash.u8(1);
        hash.entity(w.team[id]);
      }
    }

    hash.int(this.nextOrder);
    hash.int(this.orders.size);
    for (const id of ascending(this.orders)) {
      const order = this.orders.get(id);
      hash.int(id);
      hash.vec2(order.destination);
      hash.int(order.arrivalRadius);
      hash.u8(orderFlags(order.attack, order.formation));
    }
    hash.int(this.repathCursor);
    hash.int(this.pending.length);
    for (const id of this.pending) hash.int(id);

    hash.int(this.flows.size);
    for (const id of ascending(this.flows)) {
      hash.int(id);
      this.flows.get(id).hashState(hash);
    }
    if (this.batch !== null) {
      hash.u8(1);
      hash.int(this.batch.applyTick);
      hash.u64(this.batch.inputHash);
    } else {
      hash.u8(0);
    }

    hash.int(this.commands.size);
    for (const tick of ascending(this.commands)) {
      const commands = this.commands.get(tick);
      hash.int(tick);
      hash.int(commands.length);
      for (const command of commands) hashCommand(hash, command);
    }

    // last, and absent without formations: everything before has a known length
    for (const order of ascending(this.formations)) {
      const entity = this.formations.get(order);
      hash.int(order);
      hash.entity(entity);
      const formation = this.formationOf(entity);
      formation.hashState(hash);
      for (const unit of formation.members) {
        const id = w.id(unit);
        if (id >= 0 && w.formation[id] !== 0) {
          hash.u8(1);
          hash.entity(w.formation[id]);
          hash.int(w.slot[id]);
        } else {
          hash.u8(0);
        }
      }
    }
    return hash.finish();
  },
};
