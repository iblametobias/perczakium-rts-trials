import {
  ONE, s, add, sub, scale, divide, perp, normalizeOrZero, clampLengthMax, distanceSquared,
  equals, inWorldRange, gridDimensions, length2, mul, div, clampScalar, vec2,
} from './sim_math.js';
import { Grid } from './grid.js';

export const TILE_SIZE = s(8);

/** Path costs are in tenths of a tile */
const CROWD_COST = 3;
const MAX_CROWD_COST = 60;
const WALL_COST = 6;
const PULL_SLACK = 12;

// [dx, dy, cost]
const NEIGHBORS = [
  [1, 0, 10], [-1, 0, 10], [0, 1, 10], [0, -1, 10],
  [1, 1, 14], [-1, 1, 14], [1, -1, 14], [-1, -1, 14],
];

export const Tile = Object.freeze({ Open: 0, Wall: 1 });

export class GameMap {
  constructor(size) {
    if (!(inWorldRange(size) && size.x > 0 && size.y > 0)) throw new Error('invalid map size');
    this.tiles = new Grid(gridDimensions(size, TILE_SIZE), TILE_SIZE, Tile.Open);
  }

  clone() {
    const copy = Object.create(GameMap.prototype);
    copy.tiles = Object.create(Grid.prototype);
    Object.assign(copy.tiles, this.tiles, { tiles: this.tiles.tiles.slice() });
    return copy;
  }

  isOpen(x, y) {
    const g = this.tiles;
    return x >= 0 && x < g.size.x && y >= 0 && y < g.size.y && g.tiles[y * g.size.x + x] === Tile.Open;
  }
  isWall(x, y) {
    const g = this.tiles;
    return x >= 0 && x < g.size.x && y >= 0 && y < g.size.y && g.tiles[y * g.size.x + x] === Tile.Wall;
  }

  /** Returns true if the tile changed */
  set(position, tile) {
    const t = this.tiles.positionToTile(position);
    const i = this.tiles.tileToIndex(t.x, t.y);
    if (i < 0 || this.tiles.tiles[i] === tile) return false;
    this.tiles.tiles[i] = tile;
    return true;
  }

  fillRect(min, max, tile) {
    const a = this.tiles.positionToTile(min);
    const b = this.tiles.positionToTile(sub(max, vec2(s(0.001), s(0.001))));
    for (let y = a.y; y <= b.y; y++) {
      for (let x = a.x; x <= b.x; x++) {
        const i = this.tiles.tileToIndex(x, y);
        if (i >= 0) this.tiles.tiles[i] = tile;
      }
    }
  }

  /** Diagonal steps are not allowed to cut wall corners */
  canStep(x, y, dx, dy) {
    return (
      this.isOpen(x + dx, y + dy) &&
      (dx === 0 || dy === 0 || (this.isOpen(x + dx, y) && this.isOpen(x, y + dy)))
    );
  }

  /**
   * Walks every tile the segment crosses. False on a wall, or once the
   * penalties after the first tile add up to more than `budget`
   */
  clearLine(ax, ay, bx, by, penalty, budget) {
    const { tiles, size } = this.tiles;
    const cols = size.x;
    const rows = size.y;
    let x = Math.floor(ax / TILE_SIZE);
    let y = Math.floor(ay / TILE_SIZE);
    const endX = Math.floor(bx / TILE_SIZE);
    const endY = Math.floor(by / TILE_SIZE);
    const dx = bx - ax;
    const dy = by - ay;
    const sx = Math.sign(dx);
    const sy = Math.sign(dy);
    // Time of the next x crossing minus that of the next y crossing, as the
    // exact integer tx*|dy| - ty*|dx|. It stays below 2^51 for as long as both
    // axes have tiles left, which is the only time it is read
    const tx = Math.abs((x + (sx > 0 ? 1 : 0)) * TILE_SIZE - ax);
    const ty = Math.abs((y + (sy > 0 ? 1 : 0)) * TILE_SIZE - ay);
    let lead = tx * Math.abs(dy) - ty * Math.abs(dx);
    const stepX = TILE_SIZE * Math.abs(dy);
    const stepY = TILE_SIZE * Math.abs(dx);
    let spent = 0;
    if (x === endX && y === endY) return x >= 0 && x < cols && y >= 0 && y < rows && tiles[y * cols + x] === Tile.Open;
    if (!(x >= 0 && x < cols && y >= 0 && y < rows)) return false;
    let i = y * cols + x;
    while (x !== endX || y !== endY) {
      if (tiles[i] !== Tile.Open) return false;
      // equal crossing times break the tie y before x
      if (y === endY || (x !== endX && lead < 0)) {
        x += sx;
        i += sx;
        lead += stepX;
        if (x < 0 || x >= cols) return false;
      } else {
        y += sy;
        i += sy * cols;
        lead -= stepY;
        if (y < 0 || y >= rows) return false;
      }
      if (penalty !== null) {
        spent += penalty[i];
        if (spent > budget) return false;
      }
    }
    return tiles[i] === Tile.Open;
  }

  /** Whether no wall lies on the straight line between two points */
  canSee(a, b) {
    return this.clearLine(a.x, a.y, b.x, b.y, null, 0);
  }

  /** Extra cost of each tile, from the crowd around it and from nearby walls */
  penalties(load) {
    const g = this.tiles;
    const out = new Uint32Array(g.tileCount);
    for (let i = 0; i < out.length; i++) {
      const x = i % g.size.x;
      const y = Math.floor(i / g.size.x);
      let crowd = load[i];
      let wall = 0;
      for (const [dx, dy] of NEIGHBORS) {
        const n = g.tileToIndex(x + dx, y + dy);
        if (n < 0) continue;
        crowd += load[n];
        if (g.tiles[n] === Tile.Wall) wall = WALL_COST;
      }
      out[i] = Math.min(Math.floor((crowd * CROWD_COST) / 9), MAX_CROWD_COST) + wall;
    }
    return out;
  }

  /**
   * Position of a circle after pushing it out of walls. Returns `pos` itself
   * when nothing pushes
   */
  collide(pos, radius) {
    const g = this.tiles;
    const cx = Math.floor(pos.x / TILE_SIZE);
    const cy = Math.floor(pos.y / TILE_SIZE);

    // centre inside a wall: leave through the closest open side
    if (this.isWall(cx, cy)) {
      const minX = cx * g.tileSize;
      const minY = cy * g.tileSize;
      const exits = [
        [-1, 0, vec2(minX - radius, pos.y)],
        [1, 0, vec2(minX + TILE_SIZE + radius, pos.y)],
        [0, -1, vec2(pos.x, minY - radius)],
        [0, 1, vec2(pos.x, minY + TILE_SIZE + radius)],
      ];
      let best = null;
      let bestDistance = 0;
      for (const [dx, dy, p] of exits) {
        if (!this.isOpen(cx + dx, cy + dy)) continue;
        const d = distanceSquared(p, pos);
        if (best === null || d < bestDistance) {
          best = p;
          bestDistance = d;
        }
      }
      return best ?? pos;
    }

    const ax = Math.floor((pos.x - radius) / TILE_SIZE);
    const ay = Math.floor((pos.y - radius) / TILE_SIZE);
    const bx = Math.floor((pos.x + radius) / TILE_SIZE);
    const by = Math.floor((pos.y + radius) / TILE_SIZE);

    for (let y = ay; y <= by; y++) {
      for (let x = ax; x <= bx; x++) {
        if (!this.isWall(x, y)) continue;
        const minX = x * g.tileSize;
        const minY = y * g.tileSize;
        const closestX = clampScalar(pos.x, minX, minX + TILE_SIZE);
        const closestY = clampScalar(pos.y, minY, minY + TILE_SIZE);
        const dx = pos.x - closestX;
        const dy = pos.y - closestY;
        const d = length2(dx, dy);
        if (d > 0 && d < radius) {
          pos = vec2(closestX + mul(div(dx, d), radius), closestY + mul(div(dy, d), radius));
        }
      }
    }
    return pos;
  }

  hashState(hash) {
    const { size, tileSize, tiles } = this.tiles;
    hash.i32(size.x);
    hash.i32(size.y);
    hash.int(tileSize);
    for (let i = 0; i < tiles.length; i++) hash.u8(tiles[i]);
  }
}

/** Binary min-heap of Numbers */
class Heap {
  items = [];
  push(value) {
    const a = this.items;
    let i = a.length;
    a.push(value);
    while (i > 0) {
      const parent = (i - 1) >> 1;
      if (a[parent] <= value) break;
      a[i] = a[parent];
      i = parent;
    }
    a[i] = value;
  }
  pop() {
    const a = this.items;
    const top = a[0];
    const last = a.pop();
    const n = a.length;
    if (n === 0) return top;
    let i = 0;
    for (;;) {
      let c = 2 * i + 1;
      if (c >= n) break;
      if (c + 1 < n && a[c + 1] < a[c]) c++;
      if (a[c] >= last) break;
      a[i] = a[c];
      i = c;
    }
    a[i] = last;
    return top;
  }
}

/** Half the width of the pair of rays used for string pulling */
const SIDE = mul(TILE_SIZE, s(0.4));

// heap key: cost * INDEX_SPAN + tile index, so ties go to the lower index
const INDEX_SPAN = 1 << 22;

/** Waypoints towards a single goal, shared by every unit heading there */
export class FlowField {
  /** `load` is the weight of the units standing on each tile */
  constructor(map, goal, load) {
    if (!inWorldRange(goal)) throw new Error('goal outside supported world range');
    const g = map.tiles;
    const count = g.tileCount;
    if (load.length !== count) throw new Error('load size mismatch');
    const half = vec2(TILE_SIZE / 2, TILE_SIZE / 2);

    // a goal inside a wall or off the map moves to the closest open tile
    const at = g.positionToTile(goal);
    if (!map.isOpen(at.x, at.y)) {
      let closest = null;
      let best = 0;
      for (let i = 0; i < count; i++) {
        if (g.tiles[i] !== Tile.Open) continue;
        const p = add(g.indexToPosition(i), half);
        const d = distanceSquared(p, goal);
        if (closest === null || d < best) {
          closest = p;
          best = d;
        }
      }
      if (closest !== null) goal = closest;
    }

    const targets = new Array(count).fill(null);
    const penalty = map.penalties(load);

    // Dijkstra outwards from the goal
    const cost = new Array(count).fill(0xffffffff);
    const next = new Int32Array(count).fill(-1);
    // penalties collected on the way from a tile to the goal
    const crowding = new Array(count).fill(0);
    const queue = new Heap();

    const start = g.positionToIndex(goal);
    if (start >= 0) {
      cost[start] = 0;
      targets[start] = goal;
      queue.push(start);
    }

    while (queue.items.length > 0) {
      const key = queue.pop();
      const i = key % INDEX_SPAN;
      const c = (key - i) / INDEX_SPAN;
      if (c > cost[i]) continue;

      // string pull: skip ahead to the next tile's waypoint if it is visible.
      // Tiles pop in cost order, so that waypoint is already final
      const parent = next[i];
      if (parent >= 0) {
        crowding[i] = crowding[parent] + penalty[parent];
        const center = add(g.indexToPosition(i), half);
        const target = targets[parent];
        let pulled = null;
        if (target !== null) {
          const t = g.positionToIndex(target);
          if (t >= 0) {
            const budget = crowding[i] - crowding[t] + PULL_SLACK;
            if (budget < 0) throw new Error('invalid pull budget');
            // two parallel rays, so units do not get steered into corners
            const side = scale(perp(normalizeOrZero(sub(target, center))), SIDE);
            if (
              map.clearLine(center.x + side.x, center.y + side.y, target.x, target.y, penalty, budget) &&
              map.clearLine(center.x - side.x, center.y - side.y, target.x, target.y, penalty, budget)
            ) {
              pulled = target;
            }
          }
        }
        targets[i] = pulled ?? add(g.indexToPosition(parent), half);
      }

      const x = i % g.size.x;
      const y = Math.floor(i / g.size.x);
      for (const [dx, dy, step] of NEIGHBORS) {
        if (!map.canStep(x, y, dx, dy)) continue;
        const n = g.tileToIndex(x + dx, y + dy);
        if (n < 0) continue;
        const total = c + step + penalty[i];
        if (total < cost[n]) {
          cost[n] = total;
          next[n] = i;
          queue.push(total * INDEX_SPAN + n);
        }
      }
    }

    /** Where the field leads: the order's destination, or the open tile closest to it */
    this.goal = goal;
    this.size = g.size;
    this.tileSize = TILE_SIZE;
    this.targets = targets;
  }

  indexOf(position) {
    const x = Math.floor(position.x / TILE_SIZE);
    const y = Math.floor(position.y / TILE_SIZE);
    return x >= 0 && x < this.size.x && y >= 0 && y < this.size.y ? y * this.size.x + x : -1;
  }

  /** Whether there is a way from `position` to the goal */
  reaches(position) {
    const i = this.indexOf(position);
    return i >= 0 && this.targets[i] !== null;
  }

  /** Whether `position` is within `radius` of the goal with no wall in between */
  reached(map, position, radius) {
    return distanceSquared(position, this.goal) <= mul(radius, radius) && map.canSee(position, this.goal);
  }

  /** Desired movement, length 0..=1. Slows down within `arrivalRadius` of a visible goal */
  steer(position, arrivalRadius) {
    const i = this.indexOf(position);
    const target = i >= 0 ? this.targets[i] : null;
    if (target === null) return vec2(0, 0);
    return equals(target, this.goal)
      ? clampLengthMax(divide(sub(target, position), arrivalRadius), ONE)
      : normalizeOrZero(sub(target, position));
  }

  hashState(hash) {
    hash.vec2(this.goal);
    hash.i32(this.size.x);
    hash.i32(this.size.y);
    hash.int(this.tileSize);
    for (const target of this.targets) {
      if (target === null) {
        hash.u8(0);
      } else {
        hash.u8(1);
        hash.vec2(target);
      }
    }
  }
}
