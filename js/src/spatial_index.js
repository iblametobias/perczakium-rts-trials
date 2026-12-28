// Items bucketed by cell. `rebuild` takes parallel x/y arrays and fixes an
// order; callers keep their own data and look it up through `order`.
import { gridDimensions } from './sim_math.js';

export class SpatialIndex {
  constructor(size, cellSize) {
    const dimensions = gridDimensions(size, cellSize);
    this.cols = dimensions.x;
    this.rows = dimensions.y;
    this.cellSize = cellSize;
    this.start = new Int32Array(this.cols * this.rows + 1);
    this.cursor = new Int32Array(this.cols * this.rows);
    this.cellOf = new Int32Array(0);
    /** order[slot] is the index of the item in the arrays given to `rebuild` */
    this.order = new Int32Array(0);
    this.count = 0;
  }

  cellX(x) {
    const c = Math.floor(x / this.cellSize);
    return c < 0 ? 0 : c >= this.cols ? this.cols - 1 : c;
  }
  cellY(y) {
    const c = Math.floor(y / this.cellSize);
    return c < 0 ? 0 : c >= this.rows ? this.rows - 1 : c;
  }

  /** Stable: items of one cell keep their order */
  rebuild(xs, ys, count) {
    this.count = count;
    if (this.cellOf.length < count) {
      this.cellOf = new Int32Array(count * 2);
      this.order = new Int32Array(count * 2);
    }
    const { start, cursor, cellOf, order, cols } = this;
    start.fill(0);
    for (let i = 0; i < count; i++) {
      const cell = this.cellY(ys[i]) * cols + this.cellX(xs[i]);
      cellOf[i] = cell;
      start[cell + 1]++;
    }
    const cells = cursor.length;
    for (let i = 0; i < cells; i++) start[i + 1] += start[i];
    for (let i = 0; i < cells; i++) cursor[i] = start[i];
    for (let i = 0; i < count; i++) order[cursor[cellOf[i]]++] = i;
  }

  /** Every unordered pair of slots in the same or neighbouring cells, once */
  forEachPair(f) {
    const { cols, rows, start } = this;
    const offsets = [[1, 0], [-1, 1], [0, 1], [1, 1]];
    for (let cy = 0; cy < rows; cy++) {
      for (let cx = 0; cx < cols; cx++) {
        const a = cy * cols + cx;
        const a0 = start[a];
        const a1 = start[a + 1];
        if (a0 === a1) continue;
        for (let i = a0; i < a1; i++) {
          for (let j = i + 1; j < a1; j++) f(i, j);
        }
        for (const [dx, dy] of offsets) {
          const nx = cx + dx;
          const ny = cy + dy;
          if (nx < 0 || nx >= cols || ny >= rows) continue;
          const b = ny * cols + nx;
          const b0 = start[b];
          const b1 = start[b + 1];
          for (let i = a0; i < a1; i++) {
            for (let j = b0; j < b1; j++) f(i, j);
          }
        }
      }
    }
  }
}
