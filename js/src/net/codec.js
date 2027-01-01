// Hand-written little-endian wire format, the same bytes as the Rust original.
// Everything decoded here comes from the network, so nothing is trusted and the
// only error thrown is `DecodeError`.
import { Command } from '../game/command.js';
import { MAX_ID, entityKey, entityId, entityGeneration } from '../game/world.js';
import { Tile } from '../map.js';
import { vec2, WORLD_LIMIT } from '../sim_math.js';
import { MAX_PLAYERS } from './params.js';

/** Largest message either side sends or accepts */
export const MAX_MESSAGE = 4 << 20;
/** Most unit ids in one command */
export const MAX_UNITS = 100_000;
/** Most commands one player gets into one turn */
export const MAX_COMMANDS_PER_PLAYER = 64;
const MAX_TURN_COMMANDS = MAX_PLAYERS * MAX_COMMANDS_PER_PLAYER;
const MAX_REASON = 256;

export class DecodeError extends Error {
  constructor(what) {
    super(`invalid message: ${what}`);
  }
}

class Writer {
  bytes = new Uint8Array(64);
  view = new DataView(this.bytes.buffer);
  length = 0;

  reserve(n) {
    const at = this.length;
    this.length += n;
    if (this.length > this.bytes.length) {
      const next = new Uint8Array(Math.max(this.length, this.bytes.length * 2));
      next.set(this.bytes);
      this.bytes = next;
      this.view = new DataView(next.buffer);
    }
    return at;
  }
  u8(v) {
    const at = this.reserve(1);
    this.bytes[at] = v;
  }
  u32(v) {
    const at = this.reserve(4);
    this.view.setUint32(at, v, true);
  }
  u64(v) {
    const at = this.reserve(8);
    this.view.setBigUint64(at, BigInt(v), true);
  }
  i64(v) {
    const at = this.reserve(8);
    this.view.setBigInt64(at, BigInt(v), true);
  }
  raw(data) {
    const at = this.reserve(data.length);
    this.bytes.set(data, at);
  }
  /** LEB128 */
  varint(value) {
    let v = BigInt(value);
    while (v >= 0x80n) {
      this.u8(Number(v & 0x7fn) | 0x80);
      v >>= 7n;
    }
    this.u8(Number(v));
  }
  done() {
    return this.bytes.slice(0, this.length);
  }
}

const bits = (key) => (BigInt(entityGeneration(key)) << 32n) | BigInt(entityId(key));

/** Sorted ids as differences: neighbouring units take a byte each instead of 8 */
function putUnits(out, units) {
  const ids = [...new Set(units.map(bits))].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
  out.varint(ids.length);
  let previous = 0n;
  for (const id of ids) {
    out.varint(id - previous);
    previous = id;
  }
}

function putVec2(out, v) {
  out.i64(v.x);
  out.i64(v.y);
}

function putCommand(out, c) {
  switch (c.type) {
    case 'Order':
      out.u8(0);
      putUnits(out, c.units);
      putVec2(out, c.destination);
      out.u8(c.append ? 1 : 0);
      out.u8(c.attack ? 1 : 0);
      out.u8(c.formation ? 1 : 0);
      break;
    case 'ClearOrders':
      out.u8(1);
      putUnits(out, c.units);
      break;
    case 'SetTeamTask':
      out.u8(2);
      out.u64(bits(c.team));
      putVec2(out, c.destination);
      break;
    case 'ClearTeamTask':
      out.u8(3);
      out.u64(bits(c.team));
      break;
    case 'SetTile':
      out.u8(4);
      putVec2(out, c.position);
      out.u8(c.tile);
      break;
    default:
      throw new Error(`unknown command ${c.type}`);
  }
}

export function encode(message) {
  const out = new Writer();
  switch (message.type) {
    case 'Hello':
      out.u8(0);
      out.u32(message.version);
      out.u64(message.initialHash);
      break;
    case 'Start':
      out.u8(1);
      out.u32(message.version);
      out.u8(message.player);
      out.u8(message.players);
      out.u64(message.initialHash);
      break;
    case 'Reject': {
      out.u8(2);
      const reason = new TextEncoder().encode(message.reason);
      let end = Math.min(reason.length, MAX_REASON);
      // do not cut a character in half
      while (end < reason.length && (reason[end] & 0xc0) === 0x80) end--;
      out.varint(end);
      out.raw(reason.subarray(0, end));
      break;
    }
    case 'Command':
      out.u8(3);
      putCommand(out, message.command);
      break;
    case 'Turn':
      out.u8(4);
      out.u64(message.tick);
      out.varint(message.commands.length);
      for (const command of message.commands) putCommand(out, command);
      break;
    case 'Progress':
      out.u8(5);
      out.u64(message.tick);
      if (message.hash === null) {
        out.u8(0);
      } else {
        out.u8(1);
        out.u64(message.hash);
      }
      break;
    case 'Desync':
      out.u8(6);
      out.u64(message.tick);
      out.u8(message.player);
      break;
    case 'PlayerLeft':
      out.u8(7);
      out.u8(message.player);
      break;
    default:
      throw new Error(`unknown message ${message.type}`);
  }
  return out.done();
}

class Reader {
  at = 0;
  constructor(bytes) {
    this.bytes = bytes;
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  }
  get left() {
    return this.bytes.length - this.at;
  }
  skip(n) {
    if (n > this.left) throw new DecodeError('truncated');
    const at = this.at;
    this.at += n;
    return at;
  }
  u8() {
    return this.bytes[this.skip(1)];
  }
  u32() {
    return this.view.getUint32(this.skip(4), true);
  }
  u64() {
    return this.view.getBigUint64(this.skip(8), true);
  }
  /** A tick: beyond 2^53 it loses precision, and is impossible anyway */
  tick() {
    return Number(this.u64());
  }
  bool() {
    const v = this.u8();
    if (v > 1) throw new DecodeError('bad bool');
    return v === 1;
  }
  varint() {
    let value = 0n;
    for (let shift = 0n; shift < 64n; shift += 7n) {
      const byte = this.u8();
      const part = BigInt(byte & 0x7f) << shift;
      if (part >> 64n !== 0n) break;
      value |= part;
      if (byte < 0x80) return value;
    }
    throw new DecodeError('number too large');
  }
  /** A length of things at least one byte each, checked before allocating */
  count(max) {
    const n = this.varint();
    if (n > BigInt(max) || n > BigInt(this.left)) throw new DecodeError('length out of range');
    return Number(n);
  }
  entity(value) {
    const generation = Number(value >> 32n);
    const id = Number(value & 0xffffffffn);
    if (generation === 0 || id > MAX_ID) throw new DecodeError('bad entity id');
    return entityKey(id, generation);
  }
  units() {
    const count = this.count(MAX_UNITS);
    const units = [];
    let id = 0n;
    for (let i = 0; i < count; i++) {
      const delta = this.varint();
      if (delta === 0n) throw new DecodeError('repeated unit');
      id += delta;
      if (id >> 64n !== 0n) throw new DecodeError('unit id overflow');
      units.push(this.entity(id));
    }
    // the order `queueCommand` uses
    return units.sort((a, b) => a - b);
  }
  vec2() {
    const limit = BigInt(WORLD_LIMIT);
    const scalar = () => {
      const v = this.view.getBigInt64(this.skip(8), true);
      // the simulation asserts on this
      if (v < -limit || v > limit) throw new DecodeError('position out of range');
      return Number(v);
    };
    const x = scalar();
    return vec2(x, scalar());
  }
  command() {
    switch (this.u8()) {
      case 0: {
        const units = this.units();
        const destination = this.vec2();
        const append = this.bool();
        const attack = this.bool();
        const formation = this.bool();
        return Command.order(units, destination, { append, attack, formation });
      }
      case 1:
        return Command.clearOrders(this.units());
      case 2: {
        const team = this.entity(this.u64());
        return Command.setTeamTask(team, this.vec2());
      }
      case 3:
        return Command.clearTeamTask(this.entity(this.u64()));
      case 4: {
        const position = this.vec2();
        const tile = this.u8();
        if (tile !== Tile.Open && tile !== Tile.Wall) throw new DecodeError('bad tile');
        return Command.setTile(position, tile);
      }
      default:
        throw new DecodeError('unknown command tag');
    }
  }
  message() {
    switch (this.u8()) {
      case 0: {
        const version = this.u32();
        return { type: 'Hello', version, initialHash: this.u64() };
      }
      case 1: {
        const version = this.u32();
        const player = this.u8();
        const players = this.u8();
        return { type: 'Start', version, player, players, initialHash: this.u64() };
      }
      case 2: {
        const length = this.count(MAX_REASON);
        const at = this.skip(length);
        try {
          const decoder = new TextDecoder('utf-8', { fatal: true });
          return { type: 'Reject', reason: decoder.decode(this.bytes.subarray(at, at + length)) };
        } catch {
          throw new DecodeError('reason is not UTF-8');
        }
      }
      case 3:
        return { type: 'Command', command: this.command() };
      case 4: {
        const tick = this.tick();
        const count = this.count(MAX_TURN_COMMANDS);
        const commands = [];
        for (let i = 0; i < count; i++) commands.push(this.command());
        return { type: 'Turn', tick, commands };
      }
      case 5: {
        const tick = this.tick();
        return { type: 'Progress', tick, hash: this.bool() ? this.u64() : null };
      }
      case 6: {
        const tick = this.tick();
        return { type: 'Desync', tick, player: this.u8() };
      }
      case 7:
        return { type: 'PlayerLeft', player: this.u8() };
      default:
        throw new DecodeError('unknown message tag');
    }
  }
}

/** Accepts exactly one whole message, as a Uint8Array */
export function decode(bytes) {
  if (bytes.length > MAX_MESSAGE) throw new DecodeError('too long');
  const reader = new Reader(bytes);
  const message = reader.message();
  if (reader.left !== 0) throw new DecodeError('trailing bytes');
  return message;
}
