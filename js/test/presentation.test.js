// update manager, camera, selection, minimap, health bar colour
import test from 'node:test';
import assert from 'node:assert/strict';
import { Camera, panDirection, PAN_SPEED, MAX_PAN_DT, MAX_ZOOM } from '../src/camera.js';
import { UpdateManager, TICK_TIME, MAX_BACKLOG_TICKS } from '../src/update_manager.js';
import { Selection, SelectMode } from '../src/selection.js';
import { layout, contains, toWorld, fromWorld, MARGIN } from '../src/minimap.js';
import { healthColor } from '../src/render.js';
import { toSim } from '../src/presentation.js';
import { Game } from '../src/game/game.js';

const v = (x, y) => ({ x, y });
const near = (a, b, e) => Math.abs(a.x - b.x) <= e && Math.abs(a.y - b.y) <= e;

/** Runs one frame and returns how many ticks it attempted */
function frame(manager, elapsed, advances) {
  let calls = 0;
  manager.advance(elapsed, () => {
    calls++;
    return advances;
  });
  return calls;
}

test('long hitch is capped', () => {
  const manager = new UpdateManager();
  let ticks = frame(manager, 10_000, true);
  assert.equal(manager.getAlpha(), 1);
  while (frame(manager, 0, true) === 1) ticks++;
  assert.equal(ticks, MAX_BACKLOG_TICKS);
  assert.equal(manager.accumulator, 0);
});

test('normal frames accumulate', () => {
  const manager = new UpdateManager();
  assert.equal(frame(manager, 20, true), 0);
  assert.equal(frame(manager, 20, true), 0);
  assert.ok(Math.abs(manager.getAlpha() - 0.8) < 1e-6);
  assert.equal(frame(manager, 20, true), 1);
  assert.equal(manager.accumulator, 10);
});

test('refused tick stays due', () => {
  const manager = new UpdateManager();
  assert.equal(frame(manager, TICK_TIME, false), 1);
  assert.equal(manager.accumulator, TICK_TIME);
  assert.equal(manager.getAlpha(), 1);
  assert.equal(frame(manager, 0, true), 1);
  assert.equal(manager.accumulator, 0);
});

test('sub tick remainder is preserved', () => {
  const manager = new UpdateManager();
  assert.equal(frame(manager, TICK_TIME * 2 + 7, true), 1);
  assert.equal(frame(manager, 0, true), 1);
  assert.equal(manager.accumulator, 7);
});

const SCREEN = v(800, 600);
const MAP = v(1920, 1080);

test('keys give a normalised direction', () => {
  const keys = (l, r, u, d) => panDirection(l, r, u, d, null, SCREEN);
  assert.deepEqual(keys(false, false, false, false), v(0, 0));
  assert.deepEqual(keys(true, false, false, false), v(-1, 0));
  assert.deepEqual(keys(true, true, false, true), v(0, 1));
  const diagonal = keys(false, true, false, true);
  assert.ok(Math.abs(Math.hypot(diagonal.x, diagonal.y) - 1) < 1e-6);
});

test('only the edges of the window pan', () => {
  const edge = (p) => panDirection(false, false, false, false, p, SCREEN);
  assert.deepEqual(edge(v(400, 300)), v(0, 0));
  assert.deepEqual(edge(v(0, 300)), v(-1, 0));
  assert.deepEqual(edge(v(400, 599)), v(0, 1));
  assert.ok(near(edge(v(799, 0)), v(Math.SQRT1_2, -Math.SQRT1_2), 1e-6));
  assert.deepEqual(edge(v(-3, 300)), v(0, 0));
  assert.deepEqual(edge(v(400, 700)), v(0, 0));
});

test('pan speed is constant on screen and capped', () => {
  const camera = new Camera(v(0, 0));
  camera.zoom = 2;
  camera.pan(v(1, 0), 0.01);
  assert.ok(Math.abs(camera.position.x - (PAN_SPEED * 0.01) / 2) < 1e-4);
  camera.position = v(0, 0);
  camera.pan(v(1, 0), 3);
  assert.ok(Math.abs(camera.position.x - (PAN_SPEED * MAX_PAN_DT) / 2) < 1e-4);
});

test('clamps to the map and zoom range', () => {
  const camera = new Camera(v(-50, 5000));
  camera.zoom = 0.001;
  camera.clamp(SCREEN, MAP);
  assert.deepEqual(camera.position, v(0, 1080));
  assert.equal(camera.zoom, 800 / 1920);
  camera.zoom = 1000;
  camera.clamp(SCREEN, MAP);
  assert.equal(camera.zoom, MAX_ZOOM);
});

test('zoom keeps the point under the cursor', () => {
  const camera = new Camera(v(960, 540));
  const anchor = v(650, 120);
  for (const factor of [1.2, 3, 0.5]) {
    const before = camera.screenToWorld(anchor, SCREEN);
    camera.zoomAt(anchor, factor, SCREEN, MAP);
    assert.ok(near(before, camera.screenToWorld(anchor, SCREEN), 1e-3));
  }
});

// screen and world coincide here
function drag(selection, game, team, a, b, mode) {
  selection.press(a, a);
  selection.release(game, team, b, b, 1, mode);
}

test('click, box, add and remove', () => {
  const game = new Game(toSim(v(320, 320)));
  const team = game.spawnTeam();
  const other = game.spawnTeam();
  const a = game.spawnUnit(toSim(v(50, 50)), team);
  const b = game.spawnUnit(toSim(v(60, 50)), team);
  const far = game.spawnUnit(toSim(v(200, 200)), team);
  game.spawnUnit(toSim(v(52, 50)), other);
  const selection = new Selection();

  assert.equal(selection.recipients(game, team).length, 3);
  // the closest unit of the controlled team, ignoring the enemy under the cursor
  drag(selection, game, team, v(53, 50), v(53, 50), SelectMode.Replace);
  assert.deepEqual(selection.units, new Set([a]));
  assert.deepEqual(selection.recipients(game, team), [a]);
  drag(selection, game, team, v(201, 201), v(201, 201), SelectMode.Add);
  assert.deepEqual(selection.units, new Set([a, far]));
  // dragged from bottom right to top left
  drag(selection, game, team, v(80, 80), v(20, 20), SelectMode.Replace);
  assert.deepEqual(selection.units, new Set([a, b]));
  drag(selection, game, team, v(60, 50), v(60, 50), SelectMode.Remove);
  assert.deepEqual(selection.units, new Set([a]));
  drag(selection, game, team, v(300, 20), v(300, 20), SelectMode.Replace);
  assert.equal(selection.units.size, 0);
});

test('deaths never widen an order to the whole team', () => {
  const game = new Game(toSim(v(320, 320)));
  const team = game.spawnTeam();
  const a = game.spawnUnit(toSim(v(50, 50)), team);
  const b = game.spawnUnit(toSim(v(60, 50)), team);
  game.spawnUnit(toSim(v(200, 200)), team);
  const selection = new Selection();
  selection.units.add(a).add(b);

  game.entities.despawn(a);
  selection.prune(game);
  assert.deepEqual(selection.recipients(game, team), [b]);
  game.entities.despawn(b);
  selection.prune(game);
  selection.prune(game);
  assert.ok(selection.units.size === 0 && selection.isOrphaned());
  assert.deepEqual(selection.recipients(game, team), []);
  // clicking empty ground selects nothing on purpose
  drag(selection, game, team, v(300, 20), v(300, 20), SelectMode.Replace);
  assert.equal(selection.recipients(game, team).length, 1);
});

test('the minimap sits in the bottom right corner', () => {
  for (const screen of [v(800, 600), v(1920, 1080), v(2000, 300)]) {
    const rect = layout(screen, MAP);
    assert.equal(rect.x + rect.w, screen.x - MARGIN);
    assert.equal(rect.y + rect.h, screen.y - MARGIN);
    assert.ok(Math.abs(rect.w / rect.h - MAP.x / MAP.y) < 0.05);
    assert.ok(rect.h <= screen.y * 0.3 + 0.5);
  }
});

test('the minimap maps both ways and hit tests', () => {
  const rect = layout(SCREEN, MAP);
  assert.deepEqual(toWorld(rect, MAP, v(rect.x, rect.y)), v(0, 0));
  assert.ok(near(toWorld(rect, MAP, v(rect.x + rect.w / 2, rect.y + rect.h / 2)), v(960, 540), 1e-3));
  assert.deepEqual(toWorld(rect, MAP, v(10000, -10000)), v(1920, 0));
  const world = v(300, 700);
  const there = fromWorld(rect, MAP, world);
  assert.ok(contains(rect, there));
  assert.ok(near(toWorld(rect, MAP, there), world, 1e-2));
  assert.ok(!contains(rect, v(rect.x - 1, rect.y - 1)));
  assert.ok(!contains(rect, v(799, 599)));
});

test('health goes from green to red', () => {
  assert.deepEqual(healthColor(1), [0, 255, 0]);
  assert.deepEqual(healthColor(0.5), [255, 255, 0]);
  assert.deepEqual(healthColor(0), [255, 0, 0]);
});
