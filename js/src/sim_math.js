// Deterministic Q48.16 math. No presentation or floating-point dependencies.
//
// A scalar is its raw Q48.16 bits held in a Number, always a whole number, so
// `ONE` is 65536. Numbers are exact up to 2^53; the rare products and dot
// products beyond that are redone in BigInt. Results match the Rust original
// bit for bit: multiplication rounds towards -inf, division towards zero.

export const ONE = 65536;
const SAFE = Number.MAX_SAFE_INTEGER;

/** Decimal constant, rounded to the nearest Q48.16 value */
export const s = (value) => Math.round(value * ONE);

export const TICKS_PER_SECOND = 20;
export const TICK_DT = Math.floor((ONE + TICKS_PER_SECOND / 2) / TICKS_PER_SECOND);
/** Bound on world dimensions and external world coordinates */
export const WORLD_LIMIT = s(16000);

export const fromInt = (i) => i * ONE;
export const toFloat = (a) => a / ONE;
export const floorScalar = (a) => Math.floor(a / ONE) * ONE;
export const ceilScalar = (a) => Math.ceil(a / ONE) * ONE;
export const clampScalar = (v, lo, hi) => (v < lo ? lo : v > hi ? hi : v);

export function mul(a, b) {
  const p = a * b;
  if (p <= SAFE && p >= -SAFE) return Math.floor(p / ONE);
  return Number((BigInt(a) * BigInt(b)) >> 16n);
}

/** Division, truncating towards zero */
export function div(a, b) {
  if (b === 0) throw new Error('division by zero');
  const n = a * ONE;
  if (n <= SAFE && n >= -SAFE) return (n - (n % b)) / b;
  return Number(BigInt(n) / BigInt(b));
}

function bigIsqrt(n) {
  let x = BigInt(Math.floor(Math.sqrt(Number(n))));
  while (x * x > n) x -= 1n;
  while ((x + 1n) * (x + 1n) <= n) x += 1n;
  return Number(x);
}

/** Integer square root of a whole, non-negative Number no larger than 2^53 */
export function isqrt(n) {
  let r = Math.floor(Math.sqrt(n));
  while (r * r > n) r--;
  while ((r + 1) * (r + 1) <= n) r++;
  return r;
}

export function sqrt(value) {
  if (value < 0) throw new Error('negative square root');
  const n = value * ONE;
  return n <= SAFE ? isqrt(n) : bigIsqrt(BigInt(n));
}

/** (ax*bx + ay*by) >> 16 */
export function dot2(ax, ay, bx, by) {
  const x = ax * bx;
  const y = ay * by;
  const sum = x + y;
  if (x <= SAFE && x >= -SAFE && y <= SAFE && y >= -SAFE && sum <= SAFE && sum >= -SAFE) {
    return Math.floor(sum / ONE);
  }
  return Number((BigInt(ax) * BigInt(bx) + BigInt(ay) * BigInt(by)) >> 16n);
}

export const lengthSquared2 = (x, y) => dot2(x, y, x, y);

export function length2(x, y) {
  const sum = x * x + y * y;
  if (sum <= SAFE) return isqrt(sum);
  const bx = BigInt(x);
  const by = BigInt(y);
  return bigIsqrt(bx * bx + by * by);
}

// ---- vectors, as plain immutable {x, y} objects -------------------------

export const vec2 = (x, y) => ({ x, y });
export const fromInts = (x, y) => ({ x: x * ONE, y: y * ONE });
export const splat = (v) => ({ x: v, y: v });
export const ZERO = Object.freeze(vec2(0, 0));
export const X = Object.freeze(vec2(ONE, 0));

export const add = (a, b) => vec2(a.x + b.x, a.y + b.y);
export const sub = (a, b) => vec2(a.x - b.x, a.y - b.y);
export const neg = (a) => vec2(-a.x, -a.y);
export const scale = (a, k) => vec2(mul(a.x, k), mul(a.y, k));
export const divide = (a, k) => vec2(div(a.x, k), div(a.y, k));
export const componentMul = (a, b) => vec2(mul(a.x, b.x), mul(a.y, b.y));
export const dot = (a, b) => dot2(a.x, a.y, b.x, b.y);
export const lengthSquared = (a) => dot2(a.x, a.y, a.x, a.y);
export const length = (a) => length2(a.x, a.y);
export const distanceSquared = (a, b) => lengthSquared2(a.x - b.x, a.y - b.y);
export const distance = (a, b) => length2(a.x - b.x, a.y - b.y);
export const equals = (a, b) => a.x === b.x && a.y === b.y;
export const isZero = (a) => a.x === 0 && a.y === 0;
export const normalize = (a) => divide(a, length(a));
export const normalizeOrZero = (a) => (isZero(a) ? a : normalize(a));
export const perp = (a) => vec2(-a.y, a.x);
export const abs = (a) => vec2(Math.abs(a.x), Math.abs(a.y));
export const min = (a, b) => vec2(Math.min(a.x, b.x), Math.min(a.y, b.y));
export const max = (a, b) => vec2(Math.max(a.x, b.x), Math.max(a.y, b.y));
export const clamp = (v, lo, hi) => vec2(clampScalar(v.x, lo.x, hi.x), clampScalar(v.y, lo.y, hi.y));

export function clampLengthMax(v, limit) {
  // no square root when the vector is clearly short enough
  if (lengthSquared(v) < mul(limit, limit)) return v;
  const l = length(v);
  return l > limit ? scale(divide(v, l), limit) : v;
}

export const inWorldRange = (v) =>
  v.x >= -WORLD_LIMIT && v.x <= WORLD_LIMIT && v.y >= -WORLD_LIMIT && v.y <= WORLD_LIMIT;

/** Exact dimension ceil, in tiles */
export function gridDimensions(size, tileSize) {
  if (!(tileSize > 0 && size.x > 0 && size.y > 0)) throw new Error('invalid grid');
  const tiles = (n) => (n - (n % tileSize)) / tileSize + (n % tileSize !== 0 ? 1 : 0);
  return { x: tiles(size.x), y: tiles(size.y) };
}
