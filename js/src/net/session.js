// What the game loop talks to, whether it is alone, hosting or joined.
//
// Disconnect policy: when a client leaves, the others play on without it and
// its units stay where they are. When the host leaves, the session is over.
import { Kind } from '../game/world.js';
import { TILE_SIZE, Tile } from '../map.js';
import { PROTOCOL_VERSION } from './params.js';
import { encode, decode } from './codec.js';
import {
  ClientTurns, DesyncCheck, HostTurns, HASH_INTERVAL, INPUT_DELAY, applyTurn,
} from './lockstep.js';
import { Client, Server } from './transport.js';

/** A client that keeps the host waiting this long is dropped (ms) */
const STALL_TIMEOUT = 30_000;
/** Waiting shorter than this is ordinary jitter, and not worth mentioning */
const STALL_NOTICE = 500;
/** Time a rejected client gets to read why */
const REJECT_GRACE = 2_000;
/** A client with more turns waiting than this runs extra ticks */
const CATCH_UP_BACKLOG = INPUT_DELAY + 2;
/** Most extra ticks in one `advance`, so the window stays responsive */
const MAX_CATCH_UP = 4;
/** A held wall key repeats the same edit every frame; send it this seldom */
const TILE_REPEAT = 250;

const desyncText = ({ tick, player }) =>
  `DESYNC at tick ${tick}: player ${player + 1} differs from the host`;

class Local {
  pending = [];
  started = true;
  playerTeam = null;
  submit(command) {
    this.pending.push(command);
  }
  poll() {}
  advance(game) {
    applyTurn(game, this.pending.splice(0));
    return true;
  }
  status() {
    return '';
  }
  close() {}
}

class Host {
  /** Greeted clients waiting for the start */
  lobby = [];
  rejected = new Map();
  /** `[player, connection]` of every client still in the game */
  clients = [];
  check = new DesyncCheck();
  started = false;
  /** Since when, and for which player, the host has been waiting */
  stalled = null;
  notice = null;

  constructor(url, players, game) {
    // spawn order, so player n gets the n-th team on every peer
    this.teams = game.entities.all(Kind.Team);
    if (!(players >= 1 && players <= this.teams.length)) {
      throw new Error('each player needs a team');
    }
    this.server = new Server(url);
    this.players = players;
    this.initialHash = game.stateHash();
    this.turns = new HostTurns(players);
    this.startIfFull();
  }

  get playerTeam() {
    return this.started ? 0 : null;
  }

  submit(command) {
    if (!this.turns.submit(0, command)) {
      console.warn('network: too many commands in one tick, one dropped');
    }
  }

  poll() {
    for (const event of this.server.poll()) {
      if (event.type === 'Disconnected') this.left(event.id);
      else if (event.type === 'Data') {
        let message;
        try {
          message = decode(event.data);
        } catch (error) {
          this.dropClient(event.id, error.message);
          continue;
        }
        this.receive(event.id, message);
      }
    }
    for (const [id, since] of this.rejected) {
      if (performance.now() - since > REJECT_GRACE) this.server.disconnect(id);
    }
  }

  receive(id, message) {
    const player = this.clients.find((c) => c[1] === id)?.[0];
    if (message.type === 'Hello' && player === undefined && !this.lobby.includes(id)) {
      let reason = null;
      if (message.version !== PROTOCOL_VERSION) {
        reason = `version mismatch: host has protocol ${PROTOCOL_VERSION}, you have ${message.version}`;
      } else if (message.initialHash !== this.initialHash) {
        reason = "initial state differs from the host's: use the same build and unit count";
      } else if (this.started) {
        reason = 'the game has already started';
      }
      if (reason !== null) {
        console.warn(`network: rejected a client, ${reason}`);
        this.server.send(id, encode({ type: 'Reject', reason }));
        this.rejected.set(id, performance.now());
      } else {
        this.lobby.push(id);
        this.startIfFull();
      }
    } else if (message.type === 'Command' && player !== undefined) {
      if (!this.turns.submit(player, message.command)) {
        console.warn(`network: player ${player + 1} sends too much`);
      }
    } else if (message.type === 'Progress' && player !== undefined) {
      const { tick, hash } = message;
      if (!this.turns.ack(player, tick)) return this.dropClient(id, 'impossible tick');
      if (hash !== null && tick % HASH_INTERVAL === 0) {
        const desync = this.check.report(player, tick, hash);
        if (desync) this.announce(desync);
      }
    } else {
      this.dropClient(id, 'unexpected message');
    }
  }

  startIfFull() {
    if (this.started || this.lobby.length + 1 < this.players) return;
    this.started = true;
    this.lobby.splice(0).forEach((id, i) => {
      const player = i + 1;
      this.clients.push([player, id]);
      this.server.send(
        id,
        encode({
          type: 'Start',
          version: PROTOCOL_VERSION,
          player,
          players: this.players,
          initialHash: this.initialHash,
        }),
      );
    });
  }

  broadcast(message) {
    const data = encode(message);
    for (const [, id] of this.clients) this.server.send(id, data);
  }

  dropClient(id, why) {
    console.warn(`network: dropping client ${id}: ${why}`);
    this.server.disconnect(id);
    this.left(id);
  }

  left(id) {
    this.lobby = this.lobby.filter((other) => other !== id);
    this.rejected.delete(id);
    const i = this.clients.findIndex((c) => c[1] === id);
    if (i < 0) return;
    const [[player]] = this.clients.splice(i, 1);
    this.turns.leave(player);
    this.notice = `Player ${player + 1} left`;
    this.broadcast({ type: 'PlayerLeft', player });
  }

  announce(desync) {
    console.warn(desyncText(desync));
    this.broadcast({ type: 'Desync', tick: desync.tick, player: desync.player });
  }

  advance(game) {
    if (!this.started) return false;
    const player = this.turns.blockedBy(game.currentTick());
    if (player !== null) {
      const since = this.stalled?.player === player ? this.stalled.since : performance.now();
      this.stalled = { since, player };
      if (performance.now() - since > STALL_TIMEOUT) {
        const client = this.clients.find((c) => c[0] === player);
        if (client) this.dropClient(client[1], 'not keeping up');
      }
      return false;
    }
    this.stalled = null;

    for (const [tick, commands] of this.turns.seal(game, this.teams)) {
      this.broadcast({ type: 'Turn', tick, commands });
    }
    applyTurn(game, this.turns.take());

    const tick = game.currentTick();
    if (tick % HASH_INTERVAL === 0) {
      const desync = this.check.own(tick, game.stateHash());
      if (desync) this.announce(desync);
    }
    return true;
  }

  status() {
    if (this.server.failed !== null) return `Cannot host: ${this.server.failed}`;
    if (!this.started) {
      return `Hosting on ${this.server.address()}: waiting for players (${this.lobby.length + 1}/${this.players})`;
    }
    let status = `Host, team 1 (${this.clients.length + 1}/${this.players} players)`;
    if (this.stalled && performance.now() - this.stalled.since > STALL_NOTICE) {
      status += ` | waiting for player ${this.stalled.player + 1}`;
    }
    if (this.notice) status += ` | ${this.notice}`;
    if (this.check.first) status += ` | ${desyncText(this.check.first)}`;
    return status;
  }

  close() {
    this.server.close();
  }
}

class Joined {
  greeted = false;
  /** Player index, once the game has started */
  seat = null;
  turns = new ClientTurns();
  /** The game's tick, as of the last `advance` */
  tick = 0;
  /** Since when a due tick has had no turn */
  waiting = null;
  desync = null;
  notice = null;
  ended = null;

  constructor(url, game) {
    this.client = new Client(url);
    this.url = url;
    this.initialHash = game.stateHash();
  }

  get started() {
    return this.seat !== null;
  }
  get playerTeam() {
    return this.seat;
  }

  send(message) {
    this.client.send(encode(message));
  }

  submit(command) {
    this.send({ type: 'Command', command });
  }

  end(reason) {
    if (this.ended === null) {
      console.warn(`network: session ended: ${reason}`);
      this.ended = reason;
    }
  }

  poll() {
    if (this.ended !== null) return;
    let messages;
    try {
      messages = this.client.poll();
    } catch (error) {
      return this.end(`lost the host (${error.message})`);
    }
    if (!this.greeted && this.client.isConnected()) {
      this.greeted = true;
      this.send({ type: 'Hello', version: PROTOCOL_VERSION, initialHash: this.initialHash });
    }
    for (const data of messages) {
      try {
        this.receive(decode(data));
      } catch (error) {
        this.end(error.message);
      }
      if (this.ended !== null) return;
    }
  }

  receive(message) {
    switch (message.type) {
      case 'Start':
        if (message.version !== PROTOCOL_VERSION || message.initialHash !== this.initialHash) {
          this.end('the host runs a different build');
        } else if (message.player === 0 || message.player >= message.players || this.seat !== null) {
          this.end('the host sent a bad start');
        } else {
          this.seat = message.player;
        }
        break;
      case 'Reject':
        this.end(`rejected: ${message.reason}`);
        break;
      case 'Turn':
        if (!this.turns.receive(this.tick, message.tick, message.commands)) {
          this.end(`the host sent turn ${message.tick} out of turn`);
        }
        break;
      case 'Desync': {
        const desync = { tick: message.tick, player: message.player };
        console.warn(desyncText(desync));
        this.desync ??= desync;
        break;
      }
      case 'PlayerLeft':
        this.notice = `Player ${message.player + 1} left`;
        break;
      default:
        this.end('unexpected message from the host');
    }
  }

  /** One tick, telling the host about its hash when due */
  step(game) {
    const commands = this.turns.take(game.currentTick());
    if (commands === null) return false;
    applyTurn(game, commands);
    this.tick = game.currentTick();
    if (this.tick % HASH_INTERVAL === 0) {
      this.send({ type: 'Progress', tick: this.tick, hash: game.stateHash() });
    }
    return true;
  }

  advance(game) {
    if (this.seat === null || this.ended !== null) return false;
    if (!this.step(game)) {
      this.waiting ??= performance.now();
      return false;
    }
    this.waiting = null;
    for (let i = 0; i < MAX_CATCH_UP; i++) {
      if (this.turns.backlog(this.tick) <= CATCH_UP_BACKLOG || !this.step(game)) break;
    }
    this.send({ type: 'Progress', tick: this.tick, hash: null });
    return true;
  }

  status() {
    if (this.ended !== null) return `Session over: ${this.ended}`;
    if (this.seat === null) {
      return this.client.isConnected()
        ? 'Connected, waiting for the host to start'
        : `Connecting to ${this.url}...`;
    }
    let status = `Joined, team ${this.seat + 1}`;
    if (this.waiting !== null && performance.now() - this.waiting > STALL_NOTICE) {
      status += ` | waiting for the host at tick ${this.tick}`;
    }
    if (this.notice) status += ` | ${this.notice}`;
    if (this.desync) status += ` | ${desyncText(this.desync)}`;
    return status;
  }

  close() {
    this.client.close();
  }
}

export class Session {
  /** Last wall edit sent, per kind of tile */
  edits = [null, null];

  constructor(kind) {
    this.kind = kind;
  }

  /** Single player: no sockets and no delay */
  static local() {
    return new Session(new Local());
  }

  /** `game` is the initial state, which every peer must have built alike */
  static open(mode, game) {
    if (mode.type === 'Host') return Session.host(mode.url, mode.players, game);
    if (mode.type === 'Join') return Session.join(mode.url, game);
    return Session.local();
  }

  static host(url, players, game) {
    return new Session(new Host(url, players, game));
  }

  static join(url, game) {
    return new Session(new Joined(url, game));
  }

  networked() {
    return !(this.kind instanceof Local);
  }

  /** Whether the game clock should be running */
  started() {
    return this.kind.started;
  }

  /**
   * The only team this player controls; null in single player, where all of
   * them are, and before the start
   */
  playerTeam() {
    return this.kind.playerTeam;
  }

  /** The first tick found to differ, and whose it was */
  desync() {
    if (this.kind instanceof Host) return this.kind.check.first;
    return this.kind instanceof Joined ? this.kind.desync : null;
  }

  /** Why a joined game is over */
  ended() {
    return this.kind instanceof Joined ? this.kind.ended : null;
  }

  /** Hashes from clients that matched the host's */
  verifiedHashes() {
    return this.kind instanceof Host ? this.kind.check.verified : 0;
  }

  /** Asks for `command` to happen. It is dropped if the game is not running */
  submit(command) {
    if (!this.started() || this.ended() !== null || this.repeatedEdit(command)) return;
    this.kind.submit(command);
  }

  repeatedEdit(command) {
    if (command.type !== 'SetTile' || !this.networked()) return false;
    const at = `${Math.floor(command.position.x / TILE_SIZE)},${Math.floor(command.position.y / TILE_SIZE)}`;
    const i = command.tile === Tile.Wall ? 1 : 0;
    const last = this.edits[i];
    if (last && last.at === at && performance.now() - last.sent < TILE_REPEAT) return true;
    this.edits[i] = { at, sent: performance.now() };
    return false;
  }

  /** Call every frame: moves data and handles joining and leaving */
  poll() {
    this.kind.poll();
  }

  /** Runs the next tick if everything it needs is here */
  advance(game) {
    return this.kind.advance(game);
  }

  /** Text for the screen, empty in single player */
  status() {
    return this.kind.status();
  }

  close() {
    this.kind.close();
  }
}
