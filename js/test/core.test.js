// sim_math, grid, map and spatial index
import test from 'node:test';
import assert from 'node:assert/strict';
import * as M from '../src/sim_math.js';
import { Grid } from '../src/grid.js';
import { GameMap, FlowField, Tile } from '../src/map.js';
import { SpatialIndex } from '../src/spatial_index.js';

const { s, vec2, fromInts, ONE } = M;
const at = (x, y) => vec2(s(x), s(y));
const noLoad = (map) => new Uint32Array(map.tiles.tileCount);

test('exact vector math', () => {
  const a = fromInts(3, 4);
  assert.equal(M.length(a), s(5));
  assert.equal(M.lengthSquared(a), s(25));
  assert.equal(M.dot(a, M.perp(a)), 0);
  assert.deepEqual(M.sub(M.add(a, a), a), a);
  assert.equal(M.sqrt(s(25)), s(5));
  assert.ok(Math.abs(M.length(M.normalize(a)) - ONE) <= 2);
  assert.ok(M.isZero(M.normalizeOrZero(M.ZERO)));
  assert.deepEqual(M.normalizeOrZero(vec2(1, 0)), M.X);
  assert.equal(M.floorScalar(s(-0.1)), -ONE);
  assert.equal(M.floorScalar(s(1.9)), ONE);
});

test('documented range', () => {
  const p = M.splat(M.WORLD_LIMIT);
  assert.equal(M.distanceSquared(p, M.neg(p)), s(2048000000));
});

test('large products are exact', () => {
  for (const [a, b] of [[3 ** 20, -(5 ** 13)], [-(2 ** 40) - 3, 2 ** 30 + 7], [123456789, 987654321]]) {
    assert.equal(M.mul(a, b), Number((BigInt(a) * BigInt(b)) >> 16n));
  }
  assert.equal(M.div(2 ** 40 + 1, 7), Number(((2n ** 40n + 1n) << 16n) / 7n));
  assert.equal(M.length2(2 ** 30 + 1, 2 ** 30), 1518500250);
});

test('grid floor and boundary', () => {
  const grid = new Grid({ x: 4, y: 3 }, s(8));
  assert.deepEqual(grid.positionToTile(at(-0.1, 8)), { x: -1, y: 1 });
  assert.equal(grid.positionToIndex(fromInts(31, 23)), 11);
  assert.equal(grid.positionToIndex(fromInts(32, 23)), -1);
  assert.deepEqual(grid.indexToPosition(11), fromInts(24, 16));
  assert.deepEqual(M.gridDimensions(vec2(s(8) + 1, s(8)), s(8)), { x: 2, y: 1 });
});

test('spatial index keeps a stable order and visits each pair once', () => {
  const index = new SpatialIndex(fromInts(32, 32), s(8));
  index.rebuild([s(7), s(8), s(24)], [s(8), s(8), s(24)], 3);
  const pairs = [];
  index.forEachPair((a, b) => pairs.push([index.order[a], index.order[b]]));
  assert.deepEqual(pairs, [[0, 1]]);
  assert.equal(index.cellX(s(-4)), 0);
  assert.equal(index.cellY(s(-10)), 0);
});

test('flow leads around a wall', () => {
  const map = new GameMap(at(320, 320));
  map.fillRect(at(160, 0), at(176, 280), Tile.Wall);
  const goal = at(300, 20);
  const flow = new FlowField(map, goal, noLoad(map));
  let pos = at(20, 20);
  for (let i = 0; i < 2000; i++) {
    pos = map.collide(M.add(pos, flow.steer(pos, ONE)), s(1.6));
    const tile = map.tiles.positionToTile(pos);
    assert.ok(!map.isWall(tile.x, tile.y));
  }
  assert.ok(M.distance(pos, goal) < s(2), `stopped at ${pos.x / ONE}, ${pos.y / ONE}`);
});

test('open ground pulls straight to the goal', () => {
  const map = new GameMap(at(320, 320));
  const goal = at(300, 90);
  const flow = new FlowField(map, goal, noLoad(map));
  const start = at(20, 260);
  assert.ok(M.distance(flow.steer(start, ONE), M.normalize(M.sub(goal, start))) < s(1e-3));
});

test('crowded gap is avoided', () => {
  const map = new GameMap(at(320, 320));
  map.fillRect(at(160, 48), at(176, 272), Tile.Wall);
  const load = noLoad(map);
  // fill the upper gap with standing units
  for (let y = 0; y < 6; y++) {
    for (let x = 18; x < 24; x++) load[map.tiles.tileToIndex(x, y)] = 18;
  }
  const flow = new FlowField(map, at(300, 150), load);
  // slightly above the middle, so the upper gap is the shorter way
  assert.ok(flow.steer(at(40, 140), ONE).y > 0);
});

test('arrivals require visibility', () => {
  const map = new GameMap(fromInts(80, 80));
  const goal = fromInts(44, 40);
  const start = fromInts(28, 40);
  const field = new FlowField(map, goal, noLoad(map));
  assert.ok(field.reached(map, start, s(16)));
  assert.ok(!field.reached(map, start, s(15)));
  map.fillRect(fromInts(32, 0), fromInts(40, 80), Tile.Wall);
  assert.ok(!field.reached(map, start, s(16)));
  assert.ok(map.canSee(start, fromInts(28, 60)));
  assert.ok(!map.canSee(start, goal));
  assert.ok(map.canSee(start, start));
});
