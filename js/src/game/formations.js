// Keeps `Formation`s in step with the orders and units they belong to.
import { div, vec2 } from '../sim_math.js';
import { Formation } from '../formation.js';
import { Kind } from './world.js';

const ascending = (map) => [...map.keys()].sort((a, b) => a - b);

export const formationMethods = {
  /** The `Formation` on an entity, or null */
  formationOf(entity) {
    const id = this.entities.id(entity);
    return id >= 0 ? this.entities.formations[id] : null;
  },

  /** Orders whose block has reached its destination */
  arrivedFormations() {
    const arrived = new Set();
    for (const [order, entity] of this.formations) {
      if (this.formationOf(entity)?.arrived) arrived.add(order);
    }
    return arrived;
  },

  formationsMapChanged() {
    for (const formation of this.entities.formations) formation?.mapChanged();
  },

  updateFormations() {
    this.frames.clear();
    if (this.formations.size === 0 && !this.orders.values().some((order) => order.formation)) {
      return;
    }
    this.measure('formations', () => this.marchFormations());
  },

  marchFormations() {
    const rosters = this.rosters();
    const w = this.entities;

    // blocks nobody belongs to any more, and units that left theirs
    for (const order of ascending(this.formations)) {
      if (!rosters.has(order)) {
        w.despawn(this.formations.get(order));
        this.formations.delete(order);
      }
    }
    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] !== Kind.Unit || w.formation[id] === 0) continue;
      const current = this.formations.get(w.tasks[id].queue[0]);
      if (current !== w.formation[id]) w.formation[id] = 0;
    }

    for (const order of ascending(rosters)) {
      const { recruits, onwards } = rosters.get(order);
      const flow = this.flows.get(order);
      let entity = this.formations.get(order);
      if (entity === undefined) {
        const formation = Formation.create(this.map, flow, recruits);
        entity = w.spawn(Kind.Formation);
        w.formations[w.id(entity)] = formation;
        this.formations.set(order, entity);
      }

      const formation = this.formationOf(entity);
      const slots = formation.update(this.map, flow, this.mapBorder, recruits, onwards, this.tick);
      this.frames.set(entity, formation.frame(entity));

      this.giveSlots(entity, slots);
    }
  },

  /**
   * Units of each formation order being carried out, and whether another order
   * follows it. Orders still waiting for a flow field are left out
   */
  rosters() {
    const rosters = new Map();
    const w = this.entities;
    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] !== Kind.Unit) continue;
      const { queue } = w.tasks[id];
      if (queue.length === 0) continue;
      const order = queue[0];
      if (!this.orders.get(order).formation || !this.flows.has(order)) continue;
      const block = this.formations.get(order);

      let roster = rosters.get(order);
      if (!roster) rosters.set(order, (roster = { recruits: [], onwards: false }));
      if (queue.length > 1) roster.onwards = true;
      // ascending ids, so recruits come sorted by entity
      roster.recruits.push({
        entity: w.key(id),
        position: vec2(w.px[id], w.py[id]),
        velocity: vec2(w.vx[id], w.vy[id]),
        radius: w.radius[id],
        maxSpeed: div(w.thrust[id], w.drag[id]),
        slot: block !== undefined && w.formation[id] === block ? w.slot[id] : null,
      });
    }
    return rosters;
  },

  giveSlots(formation, slots) {
    const w = this.entities;
    for (const [unit, position] of slots) {
      const id = w.id(unit);
      if (position === null) {
        w.formation[id] = 0;
      } else {
        w.formation[id] = formation;
        w.slot[id] = position;
      }
    }
  },
};
