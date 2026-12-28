import { TICKS_PER_SECOND } from './sim_math.js';
import { Profiler, formatDuration } from './profiler.js';

/** Milliseconds */
export const TICK_TIME = 1000 / TICKS_PER_SECOND;

/**
 * Most ticks that can be owed. Enough to make up a few slow frames or a short
 * network stall (200 ms), small enough that a long hitch drops the rest
 * instead of playing it back as a fast-forward
 */
export const MAX_BACKLOG_TICKS = 4;

export class UpdateManager {
  profiler = new Profiler();
  lastUpdate = performance.now();
  accumulator = 0;
  textUpdate = performance.now();
  textValue = 0;

  /**
   * Runs one tick if one is due. `update` returns whether it could advance; a
   * tick that could not is kept and tried again on the next frame
   */
  update(update) {
    const now = performance.now();
    const elapsed = now - this.lastUpdate;
    this.lastUpdate = now;
    this.advance(elapsed, update);
  }

  /** `update` with the frame time passed in, so tests need not sleep */
  advance(elapsed, update) {
    this.accumulator = Math.min(this.accumulator + elapsed, TICK_TIME * MAX_BACKLOG_TICKS);
    if (this.accumulator < TICK_TIME) return;

    const start = performance.now();
    if (update()) {
      this.profiler.recordTick(performance.now() - start);
      this.accumulator -= TICK_TIME;
    }
  }

  drawProfiler(ctx) {
    if (performance.now() - this.textUpdate > 200) {
      this.textUpdate = performance.now();
      this.textValue = this.profiler.latest();
    }
    ctx.fillStyle = '#e62937';
    ctx.fillText(formatDuration(this.textValue), 12, 22);
  }

  /** Returns the current profiler and replaces it with a new empty one */
  takeProfiler() {
    const taken = this.profiler;
    this.profiler = new Profiler();
    return taken;
  }

  reset() {
    this.lastUpdate = performance.now();
    this.accumulator = 0;
  }

  getAlpha() {
    return Math.min(this.accumulator / TICK_TIME, 1);
  }
}
