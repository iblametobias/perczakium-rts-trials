// Flow fields are applied a fixed number of ticks after they are requested.
// The Rust original builds them on worker threads; here the batch is built a
// few fields per tick over the same window, from inputs captured up front, so
// the result and the tick it applies on are identical.
import { s, mul, distanceSquared, lengthSquared2, vec2 } from '../sim_math.js';
import { FlowField } from '../map.js';
import { StateHasher } from '../hash.js';
import { Kind } from './world.js';

/** Every flow field is refreshed once in this many ticks */
const REPATH_TICKS = 12;
/** A batch of flow fields is applied this many ticks after it is submitted */
export const APPLY_DELAY = 3;
/** Most fields in one batch, so that many orders cannot make it late */
export const MAX_BATCH = 8;

/** A team settling around its goal does not count as a crowd for itself */
const GOAL_CALM_RADIUS = s(160);
const STUCK_SPEED = s(5);
const STUCK_LOAD = 3;

function build(batch, count) {
  for (let i = 0; i < count && batch.fields.length < batch.jobs.length; i++) {
    const job = batch.jobs[batch.fields.length];
    batch.fields.push([job.order, new FlowField(batch.map, job.destination, job.load)]);
  }
}

export const flowMethods = {
  /** Call after editing `map` directly */
  rebuildFlowFields() {
    for (const order of this.orders.keys()) this.request(order);
    this.formationsMapChanged();
  },

  /** Batches applied so far, and how many of them were waited for (always 0 here) */
  flowBatchStats() {
    return [this.batches, this.waits];
  },

  request(order) {
    if (!this.pending.includes(order)) this.pending.push(order);
  },

  /** Refreshes one order's field at a time, to spread the cost over ticks */
  repath(active) {
    if (active.length === 0) return;
    const every = Math.max(Math.floor(REPATH_TICKS / active.length), 1);
    if (this.tick % every !== 0) return;
    const order = active[this.repathCursor % active.length];
    this.repathCursor++;
    this.request(order);
  },

  /** Applies the batch that is due, then submits pending orders if none is in flight */
  updateFlowFields() {
    const due = this.batch !== null && this.batch.applyTick === this.tick;
    const submit = this.pending.length > 0 && (due || this.batch === null);

    if (!due && !submit) {
      const batch = this.batch;
      if (batch !== null) {
        const left = batch.jobs.length - batch.fields.length;
        // spread over the ticks left, the one it is applied on included
        if (left > 0) {
          const ticks = Math.max(batch.applyTick - this.tick + 1, 1);
          this.measure('flow_fields', () => build(batch, Math.ceil(left / ticks)));
        }
      }
      return;
    }

    this.measure('flow_fields', () => {
      if (due) this.applyBatch();
      if (submit) this.submitBatch();
    });
  },

  applyBatch() {
    const batch = this.batch;
    if (batch === null) return;
    this.batch = null;
    build(batch, batch.jobs.length);
    this.batches++;
    for (const [order, flow] of batch.fields) {
      // the order may have been cancelled while its field was being built
      if (this.orders.has(order)) this.flows.set(order, flow);
    }
  },

  submitBatch() {
    // units waiting for a first field go ahead of refreshes
    this.pending.sort((a, b) => this.flows.has(a) - this.flows.has(b));
    const ids = this.pending.splice(0, Math.min(this.pending.length, MAX_BATCH));

    const map = this.map.clone();
    const jobs = ids.map((order) => {
      const { destination } = this.orders.get(order);
      return { order, destination, load: this.crowdLoad(order, destination) };
    });

    // hash of the submitted inputs, not of the fields' progress
    const hash = new StateHasher();
    map.hashState(hash);
    hash.int(jobs.length);
    for (const job of jobs) {
      hash.int(job.order);
      hash.vec2(job.destination);
      hash.int(job.load.length);
      for (let i = 0; i < job.load.length; i++) hash.u32(job.load[i]);
    }

    this.batch = {
      applyTick: this.tick + APPLY_DELAY,
      inputHash: hash.finish(),
      map,
      jobs,
      fields: [],
    };
  },

  /** Weight of the units on each tile, as seen by those carrying out `order` */
  crowdLoad(order, destination) {
    // a block walks through its own ranks, not around them
    const { formation } = this.orders.get(order);
    const load = new Uint32Array(this.map.tiles.tileCount);
    const calm = mul(GOAL_CALM_RADIUS, GOAL_CALM_RADIUS);
    const stuck = mul(STUCK_SPEED, STUCK_SPEED);
    const w = this.entities;

    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] !== Kind.Unit) continue;
      const position = vec2(w.px[id], w.py[id]);
      if (
        w.tasks[id].queue.includes(order) &&
        (formation || distanceSquared(position, destination) < calm)
      ) {
        continue;
      }
      const i = this.map.tiles.positionToIndex(position);
      if (i >= 0) load[i] += lengthSquared2(w.vx[id], w.vy[id]) < stuck ? STUCK_LOAD : 1;
    }
    return load;
  },
};
