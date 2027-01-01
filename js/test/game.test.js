import test from 'node:test';
import assert from 'node:assert/strict';
import * as M from '../src/sim_math.js';
import { Game } from '../src/game/game.js';
import { Command, CommandTickError } from '../src/game/command.js';
import { UNIT_TYPES, UNIT_STATS, UnitType } from '../src/game/units.js';
import { Kind, entityId } from '../src/game/world.js';
import { APPLY_DELAY, MAX_BATCH } from '../src/game/flow.js';
import { Tile, TILE_SIZE } from '../src/map.js';
import { StateHasher, hex } from '../src/hash.js';
import {
  at, id, position, speed, radius, tasks, queued, oneUnit, run, block, walled, offSlot, center,
} from './helpers.js';

const { s, vec2, fromInts, fromInt, add, scale, distance, ONE } = M;

function step(game, unit) {
  game.update();
  return position(game, unit);
}

test('field is held until its tick', () => {
  const start = at(160, 160);
  const { game, team, unit } = oneUnit(at(320, 320), start);
  game.setTask(at(300, 160), team);
  game.update();
  for (let i = 1; i < APPLY_DELAY; i++) assert.deepEqual(step(game, unit), start);
  assert.ok(step(game, unit).x > start.x);
  assert.deepEqual(game.flowBatchStats(), [1, 0]);
});

test('cancelled order never applies', () => {
  const start = at(160, 160);
  const { game, team, unit } = oneUnit(at(320, 320), start);
  game.setTask(at(300, 160), team);
  game.update();
  game.unsetTask(team);
  for (let i = 0; i < APPLY_DELAY * 4; i++) assert.deepEqual(step(game, unit), start);
});

test('replaced order never applies', () => {
  const start = at(160, 160);
  for (const cancelFirst of [false, true]) {
    const { game, team, unit } = oneUnit(at(320, 320), start);
    game.setTask(at(300, 160), team);
    game.update();
    if (cancelFirst) game.unsetTask(team);
    game.setTask(at(20, 160), team);
    // the second batch leaves when the stale one is due
    for (let i = 1; i < 2 * APPLY_DELAY; i++) assert.deepEqual(step(game, unit), start);
    assert.ok(step(game, unit).x < start.x);
  }
});

test('only ordered units move', () => {
  const start = at(40, 40);
  const { game, team, unit } = oneUnit(at(320, 320), start);
  const idle = game.spawnUnit(at(40, 280), team);
  game.order([unit], at(200, 40));
  run(game, 40);
  assert.ok(position(game, unit).x > start.x);
  assert.deepEqual(position(game, idle), at(40, 280));
});

test('queued waypoints are visited in order without stopping', () => {
  const first = at(200, 40);
  const second = at(200, 200);
  const { game, unit } = oneUnit(at(320, 320), at(40, 40));
  game.order([unit], first);
  game.order([unit], second, true);
  let switched = false;
  for (let tick = 0; tick < 600; tick++) {
    game.update();
    if (!switched && queued(game, unit) === 1) {
      switched = true;
      assert.ok(distance(position(game, unit), first) <= TILE_SIZE + ONE);
    }
    if (tick >= 60 && tick < 220) assert.ok(speed(game, unit) > s(10), `slowed on tick ${tick}`);
  }
  assert.ok(switched);
  assert.ok(distance(position(game, unit), second) < TILE_SIZE);
});

test('a new order replaces the queue and clearing stops', () => {
  const { game, unit } = oneUnit(at(320, 320), at(160, 160));
  game.order([unit], at(300, 160));
  game.order([unit], at(300, 300), true);
  game.order([unit], at(20, 160));
  assert.equal(queued(game, unit), 1);
  game.order([unit], at(20, 20), true);
  run(game, 40);
  game.clearOrders([unit]);
  assert.equal(queued(game, unit), 0);
  // momentum runs out, then nothing moves it
  run(game, 200);
  const rest = position(game, unit);
  run(game, 40);
  assert.ok(distance(position(game, unit), rest) < s(0.01));
  assert.equal(game.orders.size, 0);
  assert.equal(game.flows.size, 0);
});

test('a whole group moves on from a waypoint', () => {
  const game = new Game(at(640, 360));
  const team = game.spawnTeam();
  const units = block(game, team, at(40, 40), 400);
  game.order(units, at(320, 80));
  game.order(units, at(560, 280), true);
  run(game, 1500);
  assert.equal(units.filter((u) => queued(game, u) > 1).length, 0);
});

test('many orders are built over several batches', () => {
  const game = new Game(at(320, 320));
  const team = game.spawnTeam();
  const units = block(game, team, at(40, 40), MAX_BATCH * 2 + 1);
  units.forEach((unit, i) => game.order([unit], vec2(s(280), s(20) + s(14) * i)));
  run(game, APPLY_DELAY * 3 + 1);
  assert.equal(game.flows.size, units.length);
});

/** Orders, cancellations and wall edits while batches are in flight */
function scriptedRun() {
  const game = new Game(at(640, 360));
  game.map.fillRect(at(312, 80), at(328, 280), Tile.Wall);
  const corners = [at(80, 80), at(560, 280), at(80, 280), at(560, 80)];
  const teams = corners.map((corner) => {
    const team = game.spawnTeam();
    for (let i = 0; i < 100; i++) {
      const offset = scale(vec2(fromInt(i % 10), fromInt(Math.floor(i / 10))), s(4));
      game.spawnUnit(add(corner, offset), team);
    }
    return team;
  });
  teams.forEach((team, i) => game.queueNextCommand(Command.setTeamTask(team, corners[i ^ 1])));

  const hashes = [];
  for (let tick = 0; tick < 600; tick++) {
    if (tick % 7 === 0) {
      const x = s(100) + (Math.floor(tick / 7) % 40) * s(8);
      game.queueNextCommand(Command.setTile(vec2(x, s(180)), Tile.Wall));
    }
    if (tick === 41) game.queueNextCommand(Command.setTeamTask(teams[0], corners[2]));
    if (tick === 42) game.queueNextCommand(Command.clearTeamTask(teams[1]));
    if (tick === 90) game.queueNextCommand(Command.setTeamTask(teams[1], corners[0]));
    // everyone converges above the wall and fights
    if (tick === 130) {
      for (const team of teams) {
        game.queueNextCommand(Command.order(game.teamUnits(team), at(320, 48), { attack: true }));
      }
    }
    if (tick === 100) {
      const half = game.teamUnits(teams[2]).filter((_, i) => i % 2 === 0);
      game.queueNextCommand(Command.order(half, corners[3]));
      game.queueNextCommand(Command.order(half, corners[0], { append: true }));
    }
    game.update();
    hashes.push(game.stateHash());
  }
  const alive = game.entities.count(Kind.Unit);
  assert.ok(alive < 300, `the replay needs real combat, ${alive} alive`);
  return hashes;
}

function digest(hashes) {
  const hasher = new StateHasher();
  for (const hash of hashes) hasher.u64(hash);
  return hex(hasher.finish());
}

// The digest recorded by the Rust original (`REPLAY_DIGEST`): 600 ticks, bit for bit
test('replay matches the Rust original', () => {
  assert.equal(digest(scriptedRun()), 'dac40f0745529833');
});

test('commands are applied only at their tick in submission order', () => {
  const { game, unit } = oneUnit(at(320, 320), at(40, 40));
  const order = Command.order([unit, unit], at(200, 40));
  assert.throws(
    () => game.queueCommand(0, order),
    (e) => e instanceof CommandTickError && e.currentTick === 0 && e.commandTick === 0,
  );
  game.queueCommand(2, order);
  game.queueCommand(2, Command.clearOrders([unit]));
  game.queueCommand(3, order);
  game.update();
  assert.equal(game.currentTick(), 1);
  assert.equal(queued(game, unit), 0);
  game.update();
  assert.equal(queued(game, unit), 0);
  assert.equal(game.orders.size, 0);
  assert.throws(() => game.queueCommand(2, Command.clearOrders([unit])), CommandTickError);
  game.update();
  assert.equal(queued(game, unit), 1);
});

test('state hash canonicalizes command recipients', () => {
  const first = oneUnit(at(320, 320), at(40, 40));
  const b = first.game.spawnUnit(at(48, 40), first.team);
  const second = oneUnit(at(320, 320), at(40, 40));
  const d = second.game.spawnUnit(at(48, 40), second.team);
  assert.equal(first.game.stateHash(), second.game.stateHash());
  first.game.queueNextCommand(Command.clearOrders([b, first.unit, b]));
  assert.notEqual(first.game.stateHash(), second.game.stateHash());
  second.game.queueNextCommand(Command.clearOrders([second.unit, d]));
  assert.equal(first.game.stateHash(), second.game.stateHash());
});

test('state hash tracks simulation ticks', () => {
  const game = new Game(at(320, 320));
  const before = game.stateHash();
  game.update();
  assert.notEqual(before, game.stateHash());
});

test('collision separates overlapping units', () => {
  const { game, team, unit: a } = oneUnit(fromInts(320, 320), fromInts(80, 80));
  const b = game.spawnUnit(fromInts(81, 80), team);
  game.update();
  const d = distance(position(game, a), position(game, b));
  assert.ok(d >= s(3.19) && d <= s(3.21), `distance ${d / ONE}`);
});

test('wall collision preserves tangential velocity', () => {
  const { game, unit } = oneUnit(fromInts(320, 320), at(79, 40));
  game.map.fillRect(fromInts(80, 0), fromInts(88, 320), Tile.Wall);
  game.entities.vx[id(game, unit)] = fromInt(5);
  game.entities.vy[id(game, unit)] = fromInt(3);
  game.clampToMap();
  const p = position(game, unit);
  assert.ok(Math.abs(p.x - s(78.4)) <= 2);
  assert.equal(p.y, s(40));
  assert.equal(game.entities.vx[id(game, unit)], 0);
  assert.equal(game.entities.vy[id(game, unit)], fromInt(3));
});

const health = (game, unit) => game.entities.health[id(game, unit)];
const alive = (game, units) => units.filter((u) => game.entities.contains(u)).length;
const disarm = (game, unit) => (game.entities.damage[id(game, unit)] = 0);

/** Two enemies `gap` apart along x, in the middle of a 320 x 320 map */
function duel(gap) {
  const start = at(100, 160);
  const { game, team, unit: a } = oneUnit(at(320, 320), start);
  const enemy = game.spawnTeam();
  const b = game.spawnUnit(add(start, vec2(gap, 0)), enemy);
  return { game, teams: [team, enemy], a, b };
}

test('idle units damage and kill enemies in range only', () => {
  let { game, a, b } = duel(s(16));
  disarm(game, b);
  run(game, 200);
  assert.ok(!game.entities.contains(b));
  assert.equal(health(game, a), 100);
  assert.equal(game.entities.target[id(game, a)], 0);

  // beyond weapon range: idle units neither shoot nor chase
  ({ game, a, b } = duel(s(30)));
  run(game, 100);
  assert.deepEqual([health(game, a), health(game, b)], [100, 100]);
  assert.deepEqual(position(game, a), at(100, 160));
});

test('friends and teamless units are never targeted', () => {
  const { game, team, unit: a } = oneUnit(at(320, 320), at(100, 160));
  const friend = game.spawnUnit(at(110, 160), team);
  const neutral = game.spawnUnit(at(100, 170), team);
  game.entities.team[id(game, neutral)] = 0;
  game.order([a, friend], at(105, 160), false, true);
  run(game, 100);
  for (const unit of [a, friend, neutral]) assert.equal(health(game, unit), 100);
});

test('a plain move ignores enemies until it arrives', () => {
  const { game, a, b } = duel(s(16));
  disarm(game, b);
  game.order([a], at(100, 300));
  run(game, 30);
  assert.equal(health(game, b), 100);
  assert.ok(position(game, a).y > s(170));
  // arriving next to the enemy makes the unit idle, so it shoots
  game.order([a], at(100, 160));
  run(game, 400);
  assert.ok(!game.entities.contains(b));
});

test('attack move engages and then resumes', () => {
  const { game, a, b } = duel(s(60));
  disarm(game, b);
  // the enemy stands to the side of the way
  game.entities.px[id(game, b)] = s(130);
  game.entities.py[id(game, b)] = s(130);
  const destination = at(280, 160);
  game.order([a], destination, false, true);
  let held = false;
  for (let i = 0; i < 600; i++) {
    game.update();
    if (game.entities.contains(b)) held ||= speed(game, a) < ONE && health(game, b) < 100;
  }
  assert.ok(held, 'never stopped to shoot');
  assert.ok(!game.entities.contains(b));
  assert.ok(distance(position(game, a), destination) < TILE_SIZE);
});

test('shots wait for the cooldown', () => {
  const { game, a, b } = duel(s(16));
  disarm(game, b);
  game.entities.cooldown[id(game, a)] = 7;
  const shots = [];
  let last = 100;
  for (let tick = 0; tick < 40; tick++) {
    game.update();
    const now = health(game, b);
    if (now !== last) {
      assert.equal(last - now, 10);
      shots.push(tick);
      last = now;
    }
  }
  assert.ok(shots.length >= 5);
  assert.ok(shots.slice(1).every((t, i) => t - shots[i] === 7), `${shots}`);
});

test('two units can kill each other on one tick', () => {
  const { game, a, b } = duel(s(16));
  for (const unit of [a, b]) disarm(game, unit);
  // long enough for both to have a target, whatever their place in the stagger
  run(game, 8);
  for (const unit of [a, b]) {
    game.entities.health[id(game, unit)] = 10;
    game.entities.damage[id(game, unit)] = 10;
    game.entities.wait[id(game, unit)] = 0;
  }
  game.update();
  assert.ok(!game.entities.contains(a) && !game.entities.contains(b));
});

test('walls block shots and are not chased into', () => {
  for (const attack of [false, true]) {
    const { game, a, b } = duel(s(18));
    game.map.fillRect(at(104, 0), at(112, 320), Tile.Wall);
    if (attack) game.order([a], at(20, 160), false, true);
    run(game, 600);
    assert.deepEqual([health(game, a), health(game, b)], [100, 100]);
    if (attack) assert.ok(position(game, a).x < s(30));
  }
});

test('commands and orders naming dead units are harmless', () => {
  const { game, teams: [team], a, b } = duel(s(16));
  disarm(game, b);
  game.order([b], at(300, 300));
  game.queueCommand(100, Command.order([b], at(20, 20), { attack: true }));
  game.queueCommand(101, Command.clearOrders([b]));
  // b walks off, so keep it in place to die
  game.clearOrders([b]);
  game.order([b], position(game, b));
  run(game, 99);
  assert.ok(!game.entities.contains(b));
  assert.equal(game.orders.size, 0);
  assert.equal(game.flows.size, 0);
  // the id comes back with a new generation, which the old commands do not name
  const newcomer = game.spawnUnit(at(200, 200), team);
  assert.equal(entityId(newcomer), entityId(b));
  assert.notEqual(newcomer, b);
  run(game, 5);
  assert.equal(queued(game, newcomer), 0);
  assert.equal(queued(game, a), 0);
  game.order([b], at(20, 20));
  assert.equal(game.orders.size, 0);
});

test('state hash tracks combat state', () => {
  const { game, a } = duel(s(100));
  const seen = new Set([game.stateHash()]);
  game.entities.health[id(game, a)] = 99;
  seen.add(game.stateHash());
  game.entities.damage[id(game, a)] = 11;
  seen.add(game.stateHash());
  game.entities.wait[id(game, a)] = 3;
  seen.add(game.stateHash());
  assert.equal(seen.size, 4);
});

/** A few hundred units attack-moving through each other */
function battle() {
  const game = new Game(at(320, 320));
  const teams = [game.spawnTeam(), game.spawnTeam()];
  const left = block(game, teams[0], at(40, 120), 250);
  const right = block(game, teams[1], at(216, 120), 250);
  game.order(left, at(260, 150), false, true);
  game.order(right, at(60, 150), false, true);
  const hashes = [];
  for (let i = 0; i < 300; i++) {
    game.update();
    hashes.push(game.stateHash());
  }
  return { hashes, left: alive(game, left) + alive(game, right) };
}

test('a battle repeats bit for bit', () => {
  const first = battle();
  assert.ok(first.left < 300, `${first.left} alive`);
  assert.deepEqual(battle(), first);
});

const typesInTurn = (i) => UNIT_TYPES[i % 3];

test('each type reaches its own top speed', () => {
  const top = UNIT_TYPES.map((type) => {
    const game = new Game(at(1000, 320));
    const team = game.spawnTeam();
    const unit = game.spawnUnitOf(type, at(40, 160), team);
    game.setTask(at(960, 160), team);
    run(game, 60);
    const v = speed(game, unit);
    assert.ok(Math.abs(v - UNIT_STATS[type].speed) < s(0.1), `${type} at ${v / ONE}`);
    return v;
  });
  assert.ok(top[0] > top[1] && top[1] > top[2]);
});

test('a heavy unit gives way less than a light one', () => {
  const game = new Game(at(320, 320));
  const team = game.spawnTeam();
  const starts = [at(80, 80), at(81, 80)];
  const light = game.spawnUnitOf(UnitType.Light, starts[0], team);
  const heavy = game.spawnUnitOf(UnitType.Heavy, starts[1], team);
  game.update();
  const d = distance(position(game, light), position(game, heavy));
  const sum = radius(game, light) + radius(game, heavy);
  assert.ok(Math.abs(d - sum) <= s(0.01));
  const moved = [light, heavy].map((u, i) => distance(position(game, u), starts[i]));
  assert.ok(moved[1] < moved[0]);
});

test('a light unit gets past heavy ones', () => {
  const game = new Game(at(320, 320));
  const team = game.spawnTeam();
  // a fence of idle units with no room to walk between them
  for (let i = 0; i < 10; i++) {
    game.spawnUnitOf(UnitType.Heavy, vec2(s(160), s(142) + i * s(4)), team);
  }
  const light = game.spawnUnitOf(UnitType.Light, at(130, 160), team);
  const destination = at(220, 160);
  game.order([light], destination);
  run(game, 600);
  assert.ok(distance(position(game, light), destination) < TILE_SIZE);
});

test('the arrival radius grows with the size of the units', () => {
  const radiusFor = (type) => {
    const game = new Game(at(320, 320));
    const team = game.spawnTeam();
    for (let i = 0; i < 37; i++) game.spawnUnitOf(type, vec2(fromInt(i * 4 + 4), s(40)), team);
    game.setTask(at(160, 160), team);
    return game.orders.get(0).arrivalRadius;
  };
  const standard = radiusFor(UnitType.Standard);
  assert.equal(standard, M.mul(s(2.5), M.sqrt(s(37))));
  assert.ok(radiusFor(UnitType.Light) < standard);
  assert.ok(radiusFor(UnitType.Heavy) > standard);
});

test('a mixed group passes a gap and settles', () => {
  const game = new Game(at(640, 360));
  walled(game);
  const team = game.spawnTeam();
  const units = block(game, team, at(80, 150), 300, typesInTurn);
  const destination = at(500, 180);
  game.setTask(destination, team);
  run(game, 2000);
  for (const unit of units) {
    const p = position(game, unit);
    assert.ok(p.x > s(328), 'stuck');
    assert.ok(distance(p, destination) < s(60), 'left behind');
    assert.notEqual(tasks(game, unit).arrived, null);
  }
});

/** Two mixed armies attack-moving at each other through a gap */
function mixedBattle() {
  const game = new Game(at(640, 360));
  walled(game);
  const teams = [game.spawnTeam(), game.spawnTeam()];
  const left = block(game, teams[0], at(220, 150), 240, typesInTurn);
  const right = block(game, teams[1], at(350, 150), 240, typesInTurn);
  game.order(left, at(420, 180), false, true);
  game.order(right, at(220, 180), false, true);
  const hashes = [];
  for (let i = 0; i < 600; i++) {
    game.update();
    hashes.push(game.stateHash());
  }
  const w = game.entities;
  const dead = UNIT_TYPES.map(
    (type) => 160 - w.all(Kind.Unit).filter((u) => radius(game, u) === UNIT_STATS[type].radius).length,
  );
  return { hashes, dead };
}

test('a mixed battle repeats bit for bit', () => {
  const first = mixedBattle();
  assert.ok(first.dead.every((n) => n > 0), `deaths ${first.dead}`);
  assert.deepEqual(mixedBattle(), first);
});

/** Everyone stands still in a slot of its own, clear of walls and neighbours */
function assertFormedUp(game, units) {
  offSlot(game, units).forEach((off, i) => {
    const unit = units[i];
    assert.ok(off !== null && off < s(0.1), `unit ${i} is ${off === null ? 'slotless' : off / ONE} off`);
    assert.ok(speed(game, unit) < s(0.1));
    const p = position(game, unit);
    assert.ok(distance(game.map.collide(p, radius(game, unit)), p) < s(0.1));
  });
  units.forEach((a, i) => {
    for (const b of units.slice(i + 1)) {
      const gap = distance(position(game, a), position(game, b));
      assert.ok(gap > radius(game, a) + radius(game, b) + s(0.5));
    }
  });
}

function formationOfUnits(count) {
  const game = new Game(fromInts(960, 640));
  const team = game.spawnTeam();
  return { game, units: block(game, team, fromInts(60, 280), count) };
}

test('a formation marches and arrives in its slots', () => {
  const { game, units } = formationOfUnits(150);
  const goal = fromInts(700, 320);
  game.orderInFormation(units, goal);
  run(game, 400);
  // on the way: up to speed, and no one straggles
  offSlot(game, units).forEach((off, i) => {
    assert.ok(off !== null && off < s(1.5));
    assert.ok(Math.abs(speed(game, units[i]) - s(16)) < s(0.5));
  });
  run(game, 600);
  assertFormedUp(game, units);
  assert.ok(distance(center(game, units), goal) < s(3));
  // twice as wide as deep, facing the way it came
  const spread = (axis) => {
    const all = units.map((u) => position(game, u)[axis]);
    return Math.max(...all) - Math.min(...all);
  };
  assert.ok(spread('y') > M.mul(spread('x'), s(1.5)));
});

test('a lone unit goes exactly where it is sent', () => {
  const { game, units } = formationOfUnits(1);
  const goal = fromInts(200, 320);
  game.orderInFormation(units, goal);
  run(game, 400);
  assertFormedUp(game, units);
  assert.ok(distance(position(game, units[0]), goal) < s(0.1));
});

test('a mixed formation keeps to the slowest and leaves room for the largest', () => {
  const game = new Game(fromInts(960, 640));
  const team = game.spawnTeam();
  const units = Array.from({ length: 90 }, (_, i) =>
    game.spawnUnitOf(typesInTurn(i), fromInts(60 + (i % 10) * 5, 280 + Math.floor(i / 10) * 5), team),
  );
  game.orderInFormation(units, fromInts(500, 320));
  run(game, 500);
  for (const unit of units) assert.ok(Math.abs(speed(game, unit) - s(9.6)) < s(0.5));
  run(game, 1000);
  assertFormedUp(game, units);
});

test('a formation squeezes through a gap and forms up again', () => {
  const { game, units } = formationOfUnits(200);
  for (const [top, bottom] of [[0, 300], [344, 640]]) {
    game.map.fillRect(fromInts(400, top), fromInts(416, bottom), Tile.Wall);
  }
  game.orderInFormation(units, fromInts(700, 320));
  run(game, 2000);
  assertFormedUp(game, units);
});

test('slots at the destination avoid walls and the edge of the map', () => {
  // off the map's corner, inside a wall, and next to a wall painted on arrival
  for (const [goal, paint] of [[[2, 2], false], [[700, 320], false], [[700, 200], true]]) {
    const { game, units } = formationOfUnits(120);
    const wall = (x, y) => game.map.fillRect(fromInts(x, y), fromInts(x + 24, y + 24), Tile.Wall);
    wall(688, 304);
    game.orderInFormation(units, fromInts(...goal));
    run(game, 1200);
    if (paint) {
      assertFormedUp(game, units);
      wall(712, 208);
      game.rebuildFlowFields();
      run(game, 600);
    }
    assertFormedUp(game, units);
  }
});

test('a formation without a way to its goal stays put', () => {
  const { game, units } = formationOfUnits(60);
  game.map.fillRect(fromInts(400, 0), fromInts(416, 640), Tile.Wall);
  const before = center(game, units);
  game.orderInFormation(units, fromInts(700, 320));
  run(game, 600);
  assertFormedUp(game, units);
  assert.ok(distance(center(game, units), before) < s(10));
  // until someone opens one
  game.map.fillRect(fromInts(400, 280), fromInts(416, 360), Tile.Open);
  game.rebuildFlowFields();
  run(game, 1500);
  assertFormedUp(game, units);
  assert.ok(center(game, units).x > s(600));
});

test('a formation moves on from a waypoint together', () => {
  const { game, units } = formationOfUnits(100);
  const last = fromInts(400, 520);
  game.orderInFormation(units, fromInts(400, 320));
  game.orderInFormation(units, last, true);
  let switched = 0;
  for (let i = 0; i < 1400; i++) {
    game.update();
    const ahead = units.filter((u) => queued(game, u) === 1).length;
    assert.ok(ahead === 0 || ahead === units.length);
    if (ahead > 0) switched++;
  }
  assert.ok(switched > 0);
  assertFormedUp(game, units);
  assert.ok(distance(center(game, units), last) < s(3));
});

test('leaving and dying closes the ranks and the last one disbands', () => {
  const { game, units } = formationOfUnits(100);
  const goal = fromInts(600, 320);
  game.orderInFormation(units, goal);
  run(game, 100);
  assert.equal(game.formations.size, 1);
  const gone = units.slice(0, 40);
  const rest = units.slice(40);
  for (const unit of gone.slice(0, 20)) game.entities.despawn(unit);
  game.order(gone.slice(20), fromInts(200, 100));
  run(game, 1200);
  assertFormedUp(game, rest);
  assert.ok(distance(center(game, rest), goal) < s(3));
  assert.ok(offSlot(game, gone.slice(20)).every((off) => off === null));
  game.clearOrders(rest);
  game.update();
  assert.equal(game.formations.size, 0);
  assert.equal(game.frames.size, 0);
  assert.equal(game.entities.count(Kind.Formation), 0);
  assert.ok(rest.every((u) => game.entities.formation[id(game, u)] === 0));
});

test('opposing formations get past each other', () => {
  const game = new Game(fromInts(960, 640));
  const groups = [[100, 700], [700, 100]].map(([from, to]) => {
    // one team each, disarmed so that nobody shoots
    const team = game.spawnTeam();
    const units = block(game, team, fromInts(from, 300), 150);
    for (const unit of units) disarm(game, unit);
    game.orderInFormation(units, fromInts(to, 320));
    return units;
  });
  run(game, 1500);
  for (const units of groups) assertFormedUp(game, units);
});

/** Formations that fight, get walls in the way and new orders */
function formationBattle() {
  const game = new Game(fromInts(640, 360));
  const sides = [[60, 500], [500, 60]].map(([from, to]) => {
    const team = game.spawnTeam();
    const units = Array.from({ length: 160 }, (_, i) =>
      game.spawnUnitOf(typesInTurn(i), fromInts(from + (i % 16) * 5, 140 + Math.floor(i / 16) * 5), team),
    );
    return { units, destination: fromInts(to, 180) };
  });
  for (const { units, destination } of sides) {
    for (const append of [false, true]) {
      const to = add(destination, fromInts(0, append ? 100 : 0));
      game.queueNextCommand(Command.order(units, to, { append, attack: true, formation: true }));
    }
  }
  const hashes = [game.stateHash()];
  for (let tick = 0; tick < 700; tick++) {
    if (tick % 9 === 0) {
      const p = fromInts(320, 20 + ((Math.floor(tick / 9) * 8) % 320));
      game.queueNextCommand(Command.setTile(p, tick % 2 === 0 ? Tile.Wall : Tile.Open));
    }
    if (tick === 300) {
      const half = sides[0].units.filter((_, i) => i % 2 === 0);
      game.queueNextCommand(Command.order(half, fromInts(100, 60), { formation: true }));
    }
    game.update();
    hashes.push(game.stateHash());
  }
  return { hashes, left: sides.reduce((n, side) => n + alive(game, side.units), 0) };
}

// the digest of the same 701 hashes from the Rust original
test('fighting formations match the Rust original', () => {
  const { hashes, left } = formationBattle();
  assert.equal(digest(hashes), '6ff01a20f4f52bba');
  assert.ok(left >= 1 && left < 320, `${left} left`);
});

test('state hash tells formation orders apart', () => {
  const hashes = (formation) => {
    const { game, units } = formationOfUnits(4);
    game.queueNextCommand(Command.order(units, fromInts(300, 320), { formation }));
    const before = game.stateHash();
    game.update();
    return [before, game.stateHash()];
  };
  const loose = hashes(false);
  const blocked = hashes(true);
  assert.notEqual(loose[0], blocked[0]);
  assert.notEqual(loose[1], blocked[1]);
});
