// Entities and their components, stored as parallel arrays indexed by id.
//
// An entity is one Number, `id * 2^32 + generation`, so numeric order is the
// (id, generation) order of the Rust original. 0 means "no entity". Ids are
// handed out again, last freed first, with a new generation.

const SPAN = 0x100000000;
/** Ids above this would not fit in a Number next to the generation */
export const MAX_ID = (1 << 21) - 1;

export const entityKey = (id, generation) => id * SPAN + generation;
export const entityId = (key) => Math.floor(key / SPAN);
export const entityGeneration = (key) => key % SPAN;

export const Kind = Object.freeze({ Free: 0, Team: 1, Unit: 2, Formation: 3 });
export const Movement = Object.freeze({ Follow: 0, Hold: 1, Chase: 2 });

const COLUMNS = {
  kind: Uint8Array,
  generation: Uint32Array,
  // position, previous position, velocity
  px: Float64Array, py: Float64Array,
  prevX: Float64Array, prevY: Float64Array,
  vx: Float64Array, vy: Float64Array,
  mass: Float64Array,
  radius: Float64Array,
  thrust: Float64Array,
  drag: Float64Array,
  /** Team entity, 0 for a unit without one */
  team: Float64Array,
  health: Uint32Array,
  maxHealth: Uint32Array,
  range: Float64Array,
  acquireRange: Float64Array,
  damage: Uint32Array,
  cooldown: Uint32Array,
  target: Float64Array,
  wait: Uint32Array,
  movement: Uint8Array,
  chaseX: Float64Array, chaseY: Float64Array,
  /** Formation entity of a unit that has a slot, 0 for none */
  formation: Float64Array,
  slot: Int32Array,
};

export const newTasks = () => ({
  /** What a unit has been told to do, oldest first */
  queue: [],
  /** The order being steered by. Lags behind while a new field is built */
  following: null,
  /** The last order whose destination was reached with nothing queued after it */
  arrived: null,
});

export class World {
  capacity = 0;
  /** Ids ever handed out */
  length = 0;
  /** Freed ids, reused from the end */
  pending = [];
  tasks = [];
  /** `Formation` of a formation entity */
  formations = [];

  constructor() {
    this.grow(64);
  }

  grow(capacity) {
    for (const [name, Type] of Object.entries(COLUMNS)) {
      const next = new Type(capacity);
      if (this[name]) next.set(this[name]);
      this[name] = next;
    }
    this.capacity = capacity;
  }

  spawn(kind) {
    let id;
    if (this.pending.length > 0) {
      id = this.pending.pop();
    } else {
      id = this.length++;
      if (id > MAX_ID) throw new Error('too many entities');
      if (id >= this.capacity) this.grow(this.capacity * 2);
      this.generation[id] = 1;
    }
    for (const name in COLUMNS) {
      if (name !== 'generation') this[name][id] = 0;
    }
    this.kind[id] = kind;
    this.tasks[id] = kind === Kind.Unit ? newTasks() : null;
    this.formations[id] = null;
    return entityKey(id, this.generation[id]);
  }

  /** The id of a live entity, or -1 */
  id(key) {
    const id = Math.floor(key / SPAN);
    return id < this.length && this.kind[id] !== Kind.Free && this.generation[id] === key % SPAN
      ? id
      : -1;
  }

  contains(key) {
    return this.id(key) >= 0;
  }

  key(id) {
    return id * SPAN + this.generation[id];
  }

  despawn(key) {
    const id = this.id(key);
    if (id < 0) return false;
    this.kind[id] = Kind.Free;
    this.generation[id] = this.generation[id] === 0xffffffff ? 1 : this.generation[id] + 1;
    this.tasks[id] = null;
    this.formations[id] = null;
    this.pending.push(id);
    return true;
  }

  /** Every live entity of a kind, in ascending order */
  all(kind) {
    const keys = [];
    for (let id = 0; id < this.length; id++) {
      if (this.kind[id] === kind) keys.push(this.key(id));
    }
    return keys;
  }

  count(kind) {
    let n = 0;
    for (let id = 0; id < this.length; id++) if (this.kind[id] === kind) n++;
    return n;
  }
}
