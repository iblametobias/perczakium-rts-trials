// Turn and tick bookkeeping, with no sockets.
//
// Ownership is enforced once, by the host, before a turn is sealed: peers all
// execute the very same bytes, so they cannot disagree about what was dropped.
import { Kind } from '../game/world.js';
import { MAX_COMMANDS_PER_PLAYER, MAX_UNITS } from './codec.js';

/** Ticks between a command reaching the host and the tick it runs on */
export const INPUT_DELAY = 3;
/** The state is hashed and compared on every multiple of this */
export const HASH_INTERVAL = 20;
/** The host waits rather than run further than this ahead of the slowest peer */
export const MAX_LAG = 40;
/** A client keeps no turn further ahead of its own tick than this */
export const MAX_BUFFERED_TURNS = 1024;
/** Own hashes and early reports kept for comparison */
const HASH_HISTORY = 16;

/** Runs tick `game.currentTick() + 1` with the commands of its turn */
export function applyTurn(game, commands) {
  for (const command of commands) game.queueNextCommand(command);
  game.update();
}

/** What is left of `command` once limited to what `team` owns, or null */
export function restrict(game, team, command) {
  switch (command.type) {
    case 'Order':
    case 'ClearOrders': {
      const w = game.entities;
      const units = command.units.filter((unit) => {
        const id = w.id(unit);
        return id >= 0 && w.kind[id] === Kind.Unit && w.team[id] === team;
      });
      return units.length > 0 ? { ...command, units } : null;
    }
    case 'SetTeamTask':
    case 'ClearTeamTask':
      return command.team === team ? command : null;
    // walls are shared
    default:
      return command;
  }
}

const unitCount = (c) => (c.type === 'Order' || c.type === 'ClearOrders' ? c.units.length : 0);

/** The host's side: collects commands and seals them into turns. Player 0 is the host */
export class HostTurns {
  /** Sealed turns the host has not simulated yet, oldest first */
  turns = [];
  sealed = 0;

  constructor(players) {
    this.players = Array.from({ length: players }, () => ({
      present: true,
      /** Commands for the next turn, in submission order */
      pending: [],
      pendingUnits: 0,
      /** Last tick this peer said it has simulated */
      acked: 0,
    }));
  }

  /** False if the player already filled this turn and the command is dropped */
  submit(index, command) {
    const player = this.players[index];
    if (!player?.present) return false;
    const units = player.pendingUnits + unitCount(command);
    if (player.pending.length >= MAX_COMMANDS_PER_PLAYER || units > MAX_UNITS) return false;
    player.pendingUnits = units;
    player.pending.push(command);
    return true;
  }

  /** The slowest peer, if the host at `tick` has to wait for it; else null */
  blockedBy(tick) {
    let slowest = null;
    for (let i = 1; i < this.players.length; i++) {
      const p = this.players[i];
      if (p.present && tick - p.acked >= MAX_LAG) {
        if (slowest === null || p.acked < this.players[slowest].acked) slowest = i;
      }
    }
    return slowest;
  }

  /**
   * Seals every turn up to `INPUT_DELAY` past the host's tick and returns the
   * new ones as `[tick, commands]`. Commands go by player, then submission
   */
  seal(game, teams) {
    const sealed = [];
    while (this.sealed < game.currentTick() + INPUT_DELAY) {
      const turn = [];
      for (let i = 0; i < Math.min(this.players.length, teams.length); i++) {
        const player = this.players[i];
        player.pendingUnits = 0;
        for (const command of player.pending.splice(0)) {
          const allowed = restrict(game, teams[i], command);
          if (allowed !== null) turn.push(allowed);
        }
      }
      this.sealed++;
      sealed.push([this.sealed, turn]);
      this.turns.push(turn);
    }
    return sealed;
  }

  /** The host's own copy of the next turn */
  take() {
    return this.turns.shift() ?? null;
  }

  /** False for an ack that cannot be true */
  ack(index, tick) {
    const p = this.players[index];
    if (!p || !(tick >= p.acked && tick <= this.sealed)) return false;
    p.acked = tick;
    return true;
  }

  leave(index) {
    const p = this.players[index];
    if (p) {
      p.present = false;
      p.pending.length = 0;
    }
  }
}

/** A client's side: turns received and not yet simulated */
export class ClientTurns {
  turns = new Map();

  /** False for a turn already simulated, already held or absurdly early */
  receive(gameTick, tick, commands) {
    if (tick <= gameTick || tick - gameTick > MAX_BUFFERED_TURNS || this.turns.has(tick)) {
      return false;
    }
    this.turns.set(tick, commands);
    return true;
  }

  /** The turn after `gameTick`, or null if it has not arrived */
  take(gameTick) {
    const commands = this.turns.get(gameTick + 1);
    if (commands === undefined) return null;
    this.turns.delete(gameTick + 1);
    return commands;
  }

  /** Turns ready to run one after another */
  backlog(gameTick) {
    let n = 0;
    while (this.turns.has(gameTick + n + 1)) n++;
    return n;
  }
}

/**
 * Compares peers' state hashes with the host's. A peer may get to a tick before
 * the host does, so reports are held until both are in
 */
export class DesyncCheck {
  ownHashes = new Map();
  early = [];
  /** `{tick, player}` of the first desync */
  first = null;
  /** Reports that matched */
  verified = 0;

  /** Returns the desync if this is the first one found */
  own(tick, hash) {
    this.ownHashes.set(tick, hash);
    while (this.ownHashes.size > HASH_HISTORY) {
      this.ownHashes.delete(this.ownHashes.keys().next().value);
    }
    let found = null;
    this.early = this.early.filter((report) => {
      if (report.tick !== tick) return true;
      if (report.hash === hash) this.verified++;
      else found ??= { tick, player: report.player };
      return false;
    });
    return this.record(found);
  }

  report(player, tick, hash) {
    const own = this.ownHashes.get(tick);
    if (own !== undefined) {
      if (own !== hash) return this.record({ tick, player });
      this.verified++;
      return null;
    }
    // newer than anything the host has, and not a flood
    const held = this.early.filter((r) => r.player === player).length;
    let newest = -1;
    for (const t of this.ownHashes.keys()) newest = Math.max(newest, t);
    if (held < HASH_HISTORY && tick > newest) this.early.push({ player, tick, hash });
    return null;
  }

  record(found) {
    if (found === null || this.first !== null) return null;
    this.first = found;
    return found;
  }
}
