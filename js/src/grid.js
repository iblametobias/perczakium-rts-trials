// 2D dense grid stored in a flat array: index = y * width + x
import { vec2 } from './sim_math.js';

export class Grid {
  constructor(size, tileSize, fill = 0) {
    if (!(size.x > 0 && size.y > 0 && tileSize > 0)) throw new Error('invalid grid');
    this.size = { x: size.x, y: size.y };
    this.tileSize = tileSize;
    // tiles are small whole numbers
    this.tiles = new Uint8Array(size.x * size.y).fill(fill);
  }

  inBounds(x, y) {
    return 0 <= x && x < this.size.x && 0 <= y && y < this.size.y;
  }
  /** -1 if the tile is outside the grid */
  tileToIndex(x, y) {
    return this.inBounds(x, y) ? y * this.size.x + x : -1;
  }
  /** Origin of the tile, not its centre */
  tileToPosition(x, y) {
    // a whole number of tiles times the tile size
    return vec2(x * this.tileSize, y * this.tileSize);
  }
  indexToTile(i) {
    return { x: i % this.size.x, y: Math.floor(i / this.size.x) };
  }
  indexToPosition(i) {
    return vec2((i % this.size.x) * this.tileSize, Math.floor(i / this.size.x) * this.tileSize);
  }
  /** Euclidean, so negative positions work */
  positionToTile(p) {
    return { x: Math.floor(p.x / this.tileSize), y: Math.floor(p.y / this.tileSize) };
  }
  /** -1 if outside the grid */
  positionToIndex(p) {
    return this.tileToIndex(Math.floor(p.x / this.tileSize), Math.floor(p.y / this.tileSize));
  }
  worldBounds() {
    return vec2(this.size.x * this.tileSize, this.size.y * this.tileSize);
  }
  get tileCount() {
    return this.tiles.length;
  }
}

