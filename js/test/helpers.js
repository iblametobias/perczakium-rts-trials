import * as M from '../src/sim_math.js';
import { Game } from '../src/game/game.js';
import { Tile } from '../src/map.js';

const { s, vec2, fromInt, ONE } = M;
export const at = (x, y) => vec2(s(x), s(y));

export const id = (game, unit) => game.entities.id(unit);
export const position = (game, unit) => vec2(game.entities.px[id(game, unit)], game.entities.py[id(game, unit)]);
export const speed = (game, unit) => M.length2(game.entities.vx[id(game, unit)], game.entities.vy[id(game, unit)]);
export const radius = (game, unit) => game.entities.radius[id(game, unit)];
export const tasks = (game, unit) => game.entities.tasks[id(game, unit)];
export const queued = (game, unit) => tasks(game, unit).queue.length;

export function oneUnit(mapSize, start) {
  const game = new Game(mapSize);
  const team = game.spawnTeam();
  const unit = game.spawnUnit(start, team);
  return { game, team, unit };
}

export function run(game, ticks) {
  for (let i = 0; i < ticks; i++) game.update();
}

export function block(game, team, corner, count, typeOf = null) {
  const root = M.isqrt(count);
  const side = root + (root * root < count ? 1 : 0);
  return Array.from({ length: count }, (_, i) => {
    const offset = M.scale(vec2(fromInt(i % side), fromInt(Math.floor(i / side))), s(4));
    const p = M.add(corner, offset);
    return typeOf ? game.spawnUnitOf(typeOf(i), p, team) : game.spawnUnit(p, team);
  });
}

/** A wall across the middle of a 640 x 360 map, open between y = 168 and 192 */
export function walled(game) {
  for (const [top, bottom] of [[0, 168], [192, 360]]) {
    game.map.fillRect(at(312, top), at(328, bottom), Tile.Wall);
  }
}

/** Distance of each of `units` from its slot, null for one without a slot */
export function offSlot(game, units) {
  const w = game.entities;
  return units.map((unit) => {
    const i = w.id(unit);
    if (i < 0 || w.formation[i] === 0) return null;
    const formation = game.formationOf(w.formation[i]);
    if (!formation) return null;
    return M.distance(formation.frame(w.formation[i]).slot(w.slot[i]), position(game, unit));
  });
}

export const center = (game, units) =>
  M.divide(units.reduce((sum, u) => M.add(sum, position(game, u)), M.ZERO), units.length * ONE);
