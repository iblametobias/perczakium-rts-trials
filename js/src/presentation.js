// The only conversion boundary between world coordinates and presentation.
// Screen-side vectors are plain {x, y} in floating point.
import { ONE, WORLD_LIMIT, vec2 } from './sim_math.js';

export const toScreen = (v) => ({ x: v.x / ONE, y: v.y / ONE });

/**
 * Quantize user input once. Extremely remote mouse positions are bounded to
 * the documented world range; non-finite camera output is rejected.
 */
export function toSimScalar(v) {
  if (!Number.isFinite(v)) throw new Error('non-finite presentation input');
  const bound = WORLD_LIMIT / ONE;
  const scaled = Math.min(Math.max(v, -bound), bound) * ONE;
  const rounded = Math.round(scaled);
  // ties to even
  return rounded - scaled === 0.5 && rounded % 2 !== 0 ? rounded - 1 : rounded;
}

export const toSim = (v) => vec2(toSimScalar(v.x), toSimScalar(v.y));
