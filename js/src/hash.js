// FNV-1a 64 diagnostic hash over little-endian, fixed-width fields.
// The 64-bit state is kept in two 32-bit halves. The prime is 2^40 + 0x1b3.

export class StateHasher {
  lo = 0x84222325;
  hi = 0xcbf29ce4;

  u8(value) {
    const lo = (this.lo ^ value) >>> 0;
    const low = lo * 0x1b3;
    this.hi = (this.hi * 0x1b3 + Math.floor(low / 0x100000000) + lo * 256) >>> 0;
    this.lo = low >>> 0;
  }
  bool(value) {
    this.u8(value ? 1 : 0);
  }
  u32(value) {
    this.u8(value & 0xff);
    this.u8((value >>> 8) & 0xff);
    this.u8((value >>> 16) & 0xff);
    this.u8((value >>> 24) & 0xff);
  }
  i32(value) {
    this.u32(value >>> 0);
  }
  /** Any whole Number up to 2^53, as i64 or u64 */
  int(value) {
    this.u32(value >>> 0);
    this.u32(Math.floor(value / 0x100000000) >>> 0);
  }
  vec2(v) {
    this.int(v.x);
    this.int(v.y);
  }
  /** An entity key as hecs encodes it: generation << 32 | id */
  entity(key) {
    this.u32(Math.floor(key / 0x100000000));
    this.u32(key >>> 0);
  }
  u64(value) {
    this.u32(Number(value & 0xffffffffn));
    this.u32(Number(value >> 32n));
  }
  finish() {
    return (BigInt(this.hi) << 32n) | BigInt(this.lo);
  }
}

export const hex = (hash) => hash.toString(16).padStart(16, '0');
