import test from 'node:test';
import assert from 'node:assert/strict';
import { setTimeout as sleep } from 'node:timers/promises';
import * as M from '../src/sim_math.js';
import { Game } from '../src/game/game.js';
import { Command } from '../src/game/command.js';
import { entityKey } from '../src/game/world.js';
import { Tile } from '../src/map.js';
import { MAX_MESSAGE, encode, decode, DecodeError } from '../src/net/codec.js';
import {
  ClientTurns, DesyncCheck, HostTurns, HASH_INTERVAL, INPUT_DELAY, MAX_LAG, applyTurn, restrict,
} from '../src/net/lockstep.js';
import { parseArgs, PROTOCOL_VERSION } from '../src/net/params.js';
import { Session } from '../src/net/session.js';
import { Client, Server } from '../src/net/transport.js';
import { startServer } from '../server.js';
import { at, id, position } from './helpers.js';

const { s, vec2, fromInts } = M;

/** As hecs packs them: generation << 32 | id */
const entity = (generation, i) => entityKey(i, generation);

function commands() {
  // in entity order, as `queueCommand` keeps them
  const units = [entity(1, 0), entity(7, 3), entity(1, 700)];
  return [
    Command.order(units, at(-12.5, 16000), { append: true }),
    Command.clearOrders(units),
    Command.setTeamTask(entity(1, 0), at(0.25, -16000)),
    Command.clearTeamTask(entity(1, 1)),
    Command.setTile(at(8, 9), Tile.Wall),
  ];
}

function messages() {
  return [
    { type: 'Hello', version: 1, initialHash: 0xffffffffffffffffn },
    { type: 'Start', version: 1, player: 1, players: 2, initialHash: 3n },
    { type: 'Reject', reason: 'zażółć' },
    { type: 'Turn', tick: 9, commands: commands() },
    { type: 'Progress', tick: 20, hash: 5n },
    { type: 'Progress', tick: 21, hash: null },
    { type: 'Desync', tick: 40, player: 2 },
    { type: 'PlayerLeft', player: 3 },
    ...commands().map((command) => ({ type: 'Command', command })),
  ];
}

test('messages round trip and reject every truncation', () => {
  for (const message of messages()) {
    const bytes = encode(message);
    assert.deepEqual(decode(bytes), message);
    for (let length = 0; length < bytes.length; length++) {
      assert.throws(() => decode(bytes.subarray(0, length)), DecodeError, `${message.type} cut to ${length}`);
    }
    assert.throws(() => decode(new Uint8Array([...bytes, 0])), DecodeError);
  }
});

test('malformed messages are rejected', () => {
  const bad = (bytes) => assert.throws(() => decode(new Uint8Array(bytes)), DecodeError, `${bytes}`);
  const ff = (n) => new Array(n).fill(0xff);
  bad([99]);
  assert.throws(() => decode(new Uint8Array(MAX_MESSAGE + 1)), DecodeError);
  // unknown command tag
  bad([3, 9]);
  // unit counts far beyond the bytes that follow
  bad([3, 1, ...ff(9), 1]);
  bad([3, 1, 0xa0, 0x8d, 0x06]);
  // a varint that never ends
  bad([3, 1, ...ff(10)]);
  // entity bits with no generation, then the same unit twice
  bad([3, 1, 1, 5]);
  bad([3, 1, 2, 0x80, 0x80, 0x80, 0x80, 0x10, 0]);
  // turn with a huge command count
  bad([4, 1, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 0x03]);
  // reason that is not UTF-8
  bad([2, 1, 0xff]);

  const tile = encode({ type: 'Command', command: Command.setTile(M.ZERO, Tile.Open) });
  const wrong = tile.slice();
  wrong[wrong.length - 1] = 2;
  bad(wrong);
  for (const x of [2n ** 63n - 1n, -(2n ** 63n), (16000n << 16n) + 1n]) {
    const copy = tile.slice();
    new DataView(copy.buffer).setBigInt64(2, x, true);
    bad(copy);
  }
  const order = encode({ type: 'Command', command: commands()[0] });
  order[order.length - 1] = 2;
  bad(order);
  const progress = encode({ type: 'Progress', tick: 1, hash: null });
  progress[progress.length - 1] = 7;
  bad(progress);

  // any single damaged byte may decode or not, but only ever throws DecodeError
  for (const message of messages()) {
    const bytes = encode(message);
    for (let i = 0; i < bytes.length; i++) {
      for (const value of [0, 1, 0x7f, 0x80, 0xff]) {
        const damaged = bytes.slice();
        damaged[i] = value;
        try {
          decode(damaged);
        } catch (error) {
          assert.ok(error instanceof DecodeError, error.stack);
        }
      }
    }
  }
});

test('a whole team order stays small', () => {
  const units = Array.from({ length: 10_000 }, (_, i) => entity(1, i + 4));
  const bytes = encode({ type: 'Command', command: Command.clearOrders(units) });
  assert.ok(bytes.length < 11_000, `${bytes.length}`);
});

/** A few units per player, the same on every call */
function world(players) {
  const game = new Game(at(640, 360));
  const corners = [[80, 80], [520, 260], [80, 260], [520, 80]];
  const teams = [0, 1, 2, 3].map(() => game.spawnTeam());
  const units = teams.slice(0, players).map((team, t) => {
    const [x, y] = corners[t];
    return Array.from({ length: 36 }, (_, i) =>
      game.spawnUnit(fromInts(x + (i % 6) * 4, y + Math.floor(i / 6) * 4), team),
    );
  });
  return { game, teams, units };
}

const order = (units, x, y) => Command.order(units, fromInts(x, y));

test('players only command what they own', () => {
  const { game, teams, units } = world(2);
  const mixed = [units[0][0], units[1][0], entity(9, 5), entity(1, 0xffffffff), teams[0]];
  assert.deepEqual(restrict(game, teams[0], order(mixed, 100, 100)).units, [units[0][0]]);
  assert.equal(restrict(game, teams[0], order(units[1], 100, 100)), null);
  const task = (team) => Command.setTeamTask(team, M.ZERO);
  assert.notEqual(restrict(game, teams[0], task(teams[0])), null);
  assert.equal(restrict(game, teams[0], task(teams[1])), null);
  assert.equal(restrict(game, teams[0], Command.clearTeamTask(teams[1])), null);
  // a command for the other team changes nothing on either peer
  const turns = new HostTurns(2);
  assert.ok(turns.submit(1, Command.clearOrders(units[0])));
  assert.ok(turns.submit(1, task(teams[0])));
  assert.ok(turns.seal(game, teams).every(([, commands]) => commands.length === 0));
});

test('turns are ordered by player then submission', () => {
  const { game, teams, units } = world(2);
  const turns = new HostTurns(2);
  turns.submit(1, order(units[1], 1, 1));
  turns.submit(0, order(units[0], 2, 2));
  turns.submit(1, order(units[1], 3, 3));
  const sealed = turns.seal(game, teams);
  assert.deepEqual(sealed.map(([tick]) => tick), Array.from({ length: INPUT_DELAY }, (_, i) => i + 1));
  assert.deepEqual(sealed[0][1].map((c) => c.destination.x), [s(2), s(1), s(3)]);
});

test('the host waits for a slow client until it leaves', () => {
  const { game, teams } = world(2);
  const turns = new HostTurns(2);
  while (turns.blockedBy(game.currentTick()) === null) {
    turns.seal(game, teams);
    applyTurn(game, turns.take());
  }
  assert.equal(game.currentTick(), MAX_LAG);
  assert.equal(turns.blockedBy(game.currentTick()), 1);
  assert.ok(!turns.ack(1, Number.MAX_SAFE_INTEGER));
  assert.ok(turns.ack(1, 1));
  assert.ok(!turns.ack(1, 0));
  assert.equal(turns.blockedBy(game.currentTick()), null);
  turns.leave(1);
  assert.equal(turns.blockedBy(game.currentTick() + 10 * MAX_LAG), null);
});

function random(seed) {
  let state = seed;
  const mask = 0xffffffffffffffffn;
  return (n) => {
    state ^= (state << 13n) & mask;
    state ^= state >> 7n;
    state ^= (state << 17n) & mask;
    return Number(state % BigInt(n));
  };
}

function extract(queue, now) {
  const due = queue.filter((m) => m.at <= now);
  for (const m of due) queue.splice(queue.indexOf(m), 1);
  return due;
}

test('delayed and reordered delivery stays in sync', () => {
  const TICKS = 200;
  const below = random(0x123456789abcdef1n);
  const host = world(3);
  const clients = [0, 1].map(() => ({ game: world(3).game, inbox: new ClientTurns(), hashes: [] }));
  const turns = new HostTurns(3);
  const check = new DesyncCheck();
  const hostHashes = [];
  const toHost = [];
  const toClient = [];

  for (let now = 0; now < 20_000; now++) {
    for (const { peer, bytes } of extract(toHost, now)) {
      const message = decode(bytes);
      if (message.type === 'Command') {
        assert.ok(turns.submit(peer, message.command));
      } else {
        // late, so possibly older than one already seen
        turns.ack(peer, message.tick);
        if (message.hash !== null) assert.equal(check.report(peer, message.tick, message.hash), null);
      }
    }
    for (const { peer, bytes } of extract(toClient, now)) {
      const { tick, commands } = decode(bytes);
      assert.ok(clients[peer].inbox.receive(clients[peer].game.currentTick(), tick, commands));
    }

    host.units.forEach((own, player) => {
      if (below(10) !== 0) return;
      const x = below(600) + 20;
      const y = below(320) + 20;
      const kind = below(3);
      const command =
        kind === 0 ? Command.setTile(fromInts(x, y), Tile.Wall)
        : kind === 1 ? Command.clearOrders(own.filter((_, i) => i % 3 === 0))
        : order(own, x, y);
      if (player === 0) assert.ok(turns.submit(0, command));
      else toHost.push({ at: now + 1 + below(6), peer: player, bytes: encode({ type: 'Command', command }) });
    });

    if (host.game.currentTick() < TICKS && turns.blockedBy(host.game.currentTick()) === null) {
      for (const [tick, cmds] of turns.seal(host.game, host.teams)) {
        const bytes = encode({ type: 'Turn', tick, commands: cmds });
        for (const peer of [0, 1]) toClient.push({ at: now + 1 + below(12), peer, bytes });
      }
      applyTurn(host.game, turns.take());
      hostHashes.push(host.game.stateHash());
      const tick = host.game.currentTick();
      if (tick % HASH_INTERVAL === 0) assert.equal(check.own(tick, host.game.stateHash()), null);
    }

    clients.forEach(({ game, inbox, hashes }, i) => {
      if (game.currentTick() === TICKS) return;
      const cmds = inbox.take(game.currentTick());
      if (cmds === null) return;
      applyTurn(game, cmds);
      hashes.push(game.stateHash());
      const tick = game.currentTick();
      const progress = { type: 'Progress', tick, hash: tick % HASH_INTERVAL === 0 ? game.stateHash() : null };
      toHost.push({ at: now + 1 + below(6), peer: i + 1, bytes: encode(progress) });
    });

    if (hostHashes.length === TICKS && clients.every((c) => c.hashes.length === TICKS)) break;
  }

  assert.equal(hostHashes.length, TICKS);
  for (const { hashes } of clients) assert.deepEqual(hashes, hostHashes);
  assert.ok(check.verified >= TICKS / HASH_INTERVAL);
  // the run did something
  assert.notDeepEqual(position(world(3).game, host.units[0][1]), position(host.game, host.units[0][1]));
});

test('a tampered peer is reported', () => {
  const host = world(2).game;
  const client = world(2);
  client.game.entities.px[id(client.game, client.units[1][0])] += 1;
  const check = new DesyncCheck();
  for (let i = 0; i < HASH_INTERVAL; i++) {
    applyTurn(host, []);
    applyTurn(client.game, []);
  }
  // the client's report arrives before the host gets there
  assert.equal(check.report(1, HASH_INTERVAL, client.game.stateHash()), null);
  const desync = { tick: HASH_INTERVAL, player: 1 };
  assert.deepEqual(check.own(HASH_INTERVAL, host.stateHash()), desync);
  // only the first is news
  assert.equal(check.report(1, HASH_INTERVAL, 0n), null);
  assert.deepEqual(check.first, desync);
});

test('arguments', () => {
  const parse = (query) => parseArgs(query, '127.0.0.1:5000');
  const url = 'ws://127.0.0.1:5000/relay';
  assert.deepEqual(parse(''), { type: 'Local' });
  assert.deepEqual(parse('?units=100'), { type: 'Local' });
  assert.deepEqual(parse('?players=2&host'), { type: 'Host', url, players: 2 });
  assert.deepEqual(parse('?join'), { type: 'Join', url });
  assert.deepEqual(parse('?join=10.0.0.7:80'), { type: 'Join', url: 'ws://10.0.0.7:80/relay' });
  for (const bad of [
    '?host', '?players=2', '?host&players=5', '?host&players=0', '?join=nonsense',
    '?join=a:1&join=a:2', '?join&players=2', '?frobnicate',
  ]) {
    assert.throws(() => parse(bad), Error, bad);
  }
});

// ---- real sockets, loopback only ----

const DEADLINE = 30_000;

async function until(what, done) {
  const start = performance.now();
  while (!done()) {
    assert.ok(performance.now() - start < DEADLINE, `timed out: ${what}`);
    await sleep(1);
  }
}

async function relay(t) {
  const server = await startServer({ port: 0 });
  t.after(() => server.close());
  return `ws://127.0.0.1:${server.port}/relay`;
}

function peer(session, w) {
  return {
    session,
    game: w.game,
    units: w.units,
    step(limit) {
      this.session.poll();
      if (this.game.currentTick() < limit) this.session.advance(this.game);
    },
  };
}

async function connect(url, players, t) {
  const first = world(players);
  const peers = [peer(Session.host(url, players, first.game), first)];
  t.after(() => peers.forEach((p) => p.session.close()));
  // a client is refused until the host is there
  await sleep(100);
  for (let i = 1; i < players; i++) {
    // nothing moves before everyone is in
    assert.ok(!peers[0].session.advance(peers[0].game));
    const w = world(players);
    peers.push(peer(Session.join(url, w.game), w));
  }
  await until('start', () => {
    peers.forEach((p) => p.step(0));
    return peers.every((p) => p.session.started());
  });
  return peers;
}

test('loopback game stays in sync and survives leaving', async (t) => {
  const TICKS = 300;
  const peers = await connect(await relay(t), 3, t);
  assert.deepEqual(peers.map((p) => p.session.playerTeam()).sort(), [0, 1, 2]);

  let sent = 0;
  await until('the run', () => {
    for (const p of peers) p.step(TICKS);
    const tick = peers[0].game.currentTick();
    if (tick >= sent * 30 && sent < 8) {
      for (const p of peers) {
        const team = p.session.playerTeam();
        p.session.submit(order(p.units[team], 100 + ((sent * 97 + team * 151) % 440), 180));
      }
      sent++;
    }
    return (
      peers.every((p) => p.game.currentTick() >= TICKS) &&
      peers[0].session.verifiedHashes() >= 2 * (TICKS / HASH_INTERVAL)
    );
  });
  assert.equal(peers[0].session.desync(), null);

  // one client leaves, the rest play on
  peers.pop().session.close();
  await until('playing on', () => {
    peers.forEach((p) => p.step(TICKS + 4 * MAX_LAG));
    return peers.every((p) => p.game.currentTick() >= TICKS + 3 * MAX_LAG);
  });
  assert.match(peers[0].session.status(), /left/);

  // a tampered client is caught and told
  peers[1].game.setTile(fromInts(300, 40), Tile.Wall);
  await until('desync', () => {
    peers.forEach((p) => p.step(Infinity));
    return peers.every((p) => p.session.desync() !== null);
  });
  assert.deepEqual(peers[0].session.desync(), peers[1].session.desync());
  assert.match(peers[0].session.status(), /DESYNC/);

  // the host leaves, the session is over
  const client = peers.pop();
  peers.pop().session.close();
  t.after(() => client.session.close());
  await until('host gone', () => {
    client.step(Infinity);
    return client.session.ended() !== null;
  });
  assert.ok(!client.session.advance(client.game));
  assert.match(client.session.status(), /^Session over/);
});

test('a different initial state is refused', async (t) => {
  const url = await relay(t);
  const host = Session.host(url, 2, world(2).game);
  await sleep(100);
  const other = world(2).game;
  other.setTile(fromInts(300, 40), Tile.Wall);
  const client = Session.join(url, other);
  t.after(() => {
    client.close();
    host.close();
  });
  await until('rejection', () => {
    host.poll();
    client.poll();
    return client.ended() !== null;
  });
  assert.match(client.ended(), /initial state/);
  assert.ok(!host.started());
  assert.equal(PROTOCOL_VERSION, 2);
});

test('large messages cross loopback', async (t) => {
  const url = await relay(t);
  const server = new Server(url);
  await sleep(100);
  const client = new Client(url);
  t.after(() => {
    client.close();
    server.close();
  });
  const big = Uint8Array.from({ length: 1 << 20 }, (_, i) => i % 251);
  const same = (data) => Buffer.from(data).equals(Buffer.from(big));
  let peerId = null;
  let sent = false;
  let up = false;
  let down = false;
  await until('large messages', () => {
    for (const event of server.poll()) {
      if (event.type === 'Connected') peerId = event.id;
      else if (event.type === 'Data') up = same(event.data);
      else assert.fail('disconnected');
    }
    for (const data of client.poll()) down = same(data);
    if (peerId !== null && client.isConnected() && !sent) {
      server.send(peerId, big);
      client.send(big);
      sent = true;
    }
    return up && down;
  });
});
