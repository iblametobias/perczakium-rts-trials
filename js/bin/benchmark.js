// node bin/benchmark.js suite
// Appends a table for 100 to 40000 units to BENCHMARK.md (next to package.json).
// node bin/benchmark.js 100000 1 300 scaled
// Args: units, threads (only 1), measured ticks, scaled|fixed, wall edit interval, paced|unpaced
// A wall edit interval of N paints or erases one tile every N ticks, 0 never does.
// paced sleeps out the rest of each 50 ms tick, as the game does between updates.
import fs from 'node:fs';
import { execFileSync } from 'node:child_process';
import { s, sqrt, mul, div, fromInts, vec2, scale, sub, add, componentMul, ceilScalar, ONE } from '../src/sim_math.js';
import { Game } from '../src/game/game.js';
import { TILE_SIZE, Tile } from '../src/map.js';
import { Profiler, formatDuration, formatStats } from '../src/profiler.js';
import { TICK_TIME } from '../src/update_manager.js';
import { hex } from '../src/hash.js';

const WARMUP = 20;
const SUITE_UNITS = [100, 400, 1600, 10_000, 40_000];
const SUITE_TICKS = 300;

const sleep = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);

function simulate(units, ticks, mode, editEvery, paced, hash) {
  const factor = mode === 'scaled' ? sqrt(div(units * ONE, s(10000))) : ONE;
  const map = scale(fromInts(1920, 1080), factor);
  const game = new Game(map);
  const fractions = [
    vec2(s(0.25), s(0.25)),
    vec2(s(0.75), s(0.75)),
    vec2(s(0.25), s(0.75)),
    vec2(s(0.75), s(0.25)),
  ];
  const spacing = s(4);
  for (let team = 0; team < 4; team++) {
    const entity = game.spawnTeam();
    const n = Math.floor(units / 4) + (team < units % 4 ? 1 : 0);
    const width = Math.max(ceilScalar(sqrt(mul(n * ONE, div(map.x, map.y)))) / ONE, 1);
    const height = Math.ceil(n / width);
    const extent = scale(fromInts(width - 1, height - 1), spacing);
    if (!(extent.x + spacing <= mul(map.x, s(0.5)) && extent.y + spacing <= mul(map.y, s(0.5)))) {
      throw new Error('Requested units do not fit without overlap; use scaled mode');
    }
    const center = componentMul(fractions[team], map);
    for (let i = 0; i < n; i++) {
      const offset = sub(scale(fromInts(i % width, Math.floor(i / width)), spacing), scale(extent, s(0.5)));
      game.spawnUnit(add(center, offset), entity);
    }
    game.setTask(componentMul(fractions[team ^ 1], map), entity);
  }

  const profiler = new Profiler();
  const hashes = [];
  let edits = 0;
  for (let tick = 0; tick < WARMUP + ticks; tick++) {
    const start = performance.now();

    // a 100 tile stroke down the middle, painted and then erased
    if (editEvery !== 0 && tick >= WARMUP && tick % editEvery === 0) {
      const tile = Math.floor(edits / 100) % 2 === 0 ? Tile.Wall : Tile.Open;
      const offset = vec2(0, (edits % 100) * TILE_SIZE);
      game.setTile(add(componentMul(map, vec2(s(0.5), s(0.15))), offset), tile);
      edits++;
    }

    game.update();
    if (tick >= WARMUP) profiler.recordTick(performance.now() - start);
    if (hash) hashes.push(game.stateHash());
    if (paced) sleep(Math.max(TICK_TIME - (performance.now() - start), 0));
  }

  return { game, map, stats: profiler.getStats(), hashes };
}

/** Runs the whole table twice per size and appends it; every tick has to match */
function suite() {
  let commit = '';
  try {
    commit = execFileSync('git', ['describe', '--always', '--dirty'], { encoding: 'utf8' }).trim();
  } catch {
    // not in a repository
  }
  let table =
    `\n## ${process.arch}-${process.platform}, node ${process.version}, 1 thread, commit ${commit}\n\n` +
    `${SUITE_TICKS} ticks after ${WARMUP} warmup, scaled map, budget 50 ms per tick.\n\n` +
    'Times are per tick after warmup. `flow_fields` is per invocation (only ticks that apply, ' +
    'submit or build) and includes warmup.\n\n' +
    '|units|avg|med|p99|max|flow avg|flow p99|determinism|\n|-|-|-|-|-|-|-|-|\n';

  for (const units of SUITE_UNITS) {
    console.error(`${units} units...`);
    const first = simulate(units, SUITE_TICKS, 'scaled', 0, false, true);
    const second = simulate(units, SUITE_TICKS, 'scaled', 0, false, true);
    const same = first.hashes.every((h, i) => h === second.hashes[i]);
    const flow = first.game.takeProfilers().get('flow_fields').getStats();
    // zero means no batch was ever submitted
    const time = (t) => (t === 0 ? '-' : formatDuration(t));
    const { avg, med, p99, max } = first.stats;
    const row =
      `|${units}|${[avg, med, p99, max].map(formatDuration).join('|')}|${time(flow.avg)}|` +
      `${time(flow.p99)}|${same ? 'ok' : 'DIVERGED'} \`${hex(first.hashes.at(-1))}\`|\n`;
    process.stderr.write(row);
    table += row;
  }
  fs.appendFileSync(new URL('../BENCHMARK.md', import.meta.url), table);
}

const args = process.argv.slice(2);
if (args[0] === 'suite') {
  suite();
} else {
  const units = Number(args[0] ?? 100_000);
  const threads = Number(args[1] ?? 1);
  const ticks = Number(args[2] ?? 300);
  const mode = args[3] ?? 'scaled';
  const editEvery = Number(args[4] ?? 0);
  const pacing = args[5] ?? 'unpaced';
  if (!(units >= 4 && ticks > 0 && threads === 1)) {
    throw new Error('need units >= 4, ticks > 0 and threads 1: the port is single-threaded');
  }
  if (!['fixed', 'scaled'].includes(mode) || !['paced', 'unpaced'].includes(pacing)) {
    throw new Error('mode is scaled|fixed, pacing is paced|unpaced');
  }

  const run = simulate(units, ticks, mode, editEvery, pacing === 'paced', false);
  const { avg, med, p99, max } = run.stats;
  console.log('units,threads,mode,ticks,mean_ms,median_ms,p99_ms,max_ms,theoretical_tps');
  console.log(
    `${units},${threads},${mode},${ticks},${[avg, med, p99, max].map((t) => t.toFixed(3)).join(',')},${(1000 / avg).toFixed(2)}`,
  );
  console.error(
    `Map: ${Math.round(run.map.x / ONE)} x ${Math.round(run.map.y / ONE)}; simulation dt=50ms; warmup: ${WARMUP} ticks`,
  );
  console.error('Phase stats (per invocation, INCLUDING warmup; grid x3, collisions x2 per tick):');
  for (const [name, profiler] of [...run.game.takeProfilers()].sort()) {
    console.error(`${name}: ${formatStats(profiler.getStats())}`);
  }
  console.error(`Flow batches (including warmup): ${run.game.flowBatchStats()[0]}`);
  console.error(`Peak RSS: ${Math.round(process.resourceUsage().maxRSS / 1024)} MB`);
}
