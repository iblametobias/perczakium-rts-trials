// The initial state of the game, which every peer builds for itself.
import { s, splat, vec2, add, sub, scale, divide, fromInts, isqrt } from './sim_math.js';
import { Game } from './game/game.js';
import { Command } from './game/command.js';
import { UnitType } from './game/units.js';
import { Tile } from './map.js';

export const DEFAULT_UNITS_PER_TEAM = 2500;

export function setup(unitsPerTeam = DEFAULT_UNITS_PER_TEAM) {
  const border = fromInts(1920, 1080);
  const game = new Game(border);

  for (const [min, max] of [
    [[944, 272], [976, 808]],
    [[400, 528], [760, 552]],
    [[1160, 528], [1520, 552]],
  ]) {
    game.map.fillRect(fromInts(...min), fromInts(...max), Tile.Wall);
  }

  const teams = [0, 1, 2, 3].map(() => game.spawnTeam());
  const spacing = s(4);
  const pos = splat(s(240));
  const positions = [
    pos,
    sub(border, pos),
    vec2(pos.x, border.y - pos.y),
    vec2(border.x - pos.x, pos.y),
  ];

  const width = isqrt(unitsPerTeam);
  const height = Math.floor(unitsPerTeam / width);
  const blockCenter = divide(scale(fromInts(width - 1, height - 1), spacing), s(2));
  teams.forEach((team, t) => {
    for (let i = 0; i < unitsPerTeam; i++) {
      const row = Math.floor(i / width);
      const position = add(sub(scale(fromInts(i % width, row), spacing), blockCenter), positions[t]);
      // stripes of rows: one heavy and two light in every six
      const stripe = row % 6;
      const kind =
        stripe === 0 ? UnitType.Heavy
        : stripe === 2 || stripe === 4 ? UnitType.Light
        : UnitType.Standard;
      game.spawnUnitOf(kind, position, team);
    }
  });

  const tasks = [[0, 1, 2, 3], [1, 0, 3, 2], [2, 3, 0, 1], [3, 2, 1, 0]];
  let current = 0;
  const changeTask = () => {
    current = (current + 1) % tasks.length;
    return teams.map((team, t) => Command.setTeamTask(team, positions[tasks[current][t]]));
  };

  // part of the initial state
  for (const command of changeTask()) game.queueNextCommand(command);

  return { game, teams, changeTask };
}
