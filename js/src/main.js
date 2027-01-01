import { Camera, CameraControls } from './camera.js';
import { Command } from './game/command.js';
import { Kind } from './game/world.js';
import { Tile } from './map.js';
import { Minimap } from './minimap.js';
import { parseArgs, USAGE } from './net/params.js';
import { Session } from './net/session.js';
import { toScreen, toSim } from './presentation.js';
import { formatDuration, formatStats } from './profiler.js';
import { Renderer } from './render.js';
import { SelectMode, Selection } from './selection.js';
import { DEFAULT_UNITS_PER_TEAM, setup } from './setup.js';
import { UpdateManager } from './update_manager.js';
import { Input } from './input.js';

const LEFT = 0;
const RIGHT = 2;
const TEAM_COLORS = [
  [230, 41, 55], // red
  [0, 121, 241], // blue
  [200, 122, 255], // purple
  [255, 255, 255], // white
];

const canvas = document.getElementById('screen');
const ctx = canvas.getContext('2d', { alpha: false });

function fail(message) {
  canvas.width = innerWidth;
  canvas.height = innerHeight;
  ctx.fillStyle = '#e62937';
  ctx.font = '16px monospace';
  message.split('\n').forEach((line, i) => ctx.fillText(line, 12, 24 + 20 * i));
}

function start() {
  const mode = parseArgs(location.search, location.host);
  const units = Number(new URLSearchParams(location.search).get('units') ?? DEFAULT_UNITS_PER_TEAM);
  if (!(Number.isInteger(units) && units >= 1 && units <= 10_000)) {
    throw new Error('units must be 1 to 10000 per team');
  }

  const { game, teams, changeTask } = setup(units);
  const mapBorder = toScreen(game.mapBorder);
  const renderer = new Renderer();
  teams.forEach((team, i) => renderer.setTeamColor(team, TEAM_COLORS[i]));
  const camera = new Camera({ x: mapBorder.x / 2, y: mapBorder.y / 2 });
  const cameraControls = new CameraControls();
  const minimap = new Minimap();
  const updateManager = new UpdateManager();
  const selection = new Selection();
  const input = new Input(canvas);
  const session = Session.open(mode, game);

  let selectedTeam = null;
  let joinedTeam = null;
  let inFormation = false;
  let running = true;
  let lastFrame = performance.now();

  const unitCount = game.entities.count(Kind.Unit);
  console.log(`Unit count: ${unitCount}`);
  addEventListener('pagehide', () => session.close());
  // Ctrl+W cannot be taken from the browser, and Ctrl is held to attack-move
  // while W pans, so ask before the tab closes
  addEventListener('beforeunload', (event) => {
    if (running && (input.isKeyDown('ControlLeft') || input.isKeyDown('ControlRight'))) {
      event.preventDefault();
    }
  });

  function quit() {
    running = false;
    const perf = updateManager.takeProfiler().getStats();
    console.log(
      `|Benchmark|${unitCount}|${formatDuration(perf.avg)}|${formatDuration(perf.med)}|${formatDuration(perf.p99)}|`,
    );
    console.log(`update\n${formatStats(perf)}\n`);
    for (const [name, profiler] of game.takeProfilers()) {
      console.log(`${name}\n${formatStats(profiler.getStats())}\n`);
    }
    session.close();
    ctx.fillStyle = '#e62937';
    ctx.fillText('Stopped. Statistics are in the console; reload to play again.', 12, 90);
  }

  function step() {
    session.poll();
    // no ticks are owed for the time spent waiting for players
    if (!session.started()) updateManager.reset();
    updateManager.update(() => session.advance(game));
    selection.prune(game);
  }

  function frame() {
    if (!running) return;
    const now = performance.now();
    const frameTime = (now - lastFrame) / 1000;
    lastFrame = now;

    const screen = { x: canvas.clientWidth, y: canvas.clientHeight };
    const ratio = devicePixelRatio || 1;
    const width = Math.round(screen.x * ratio);
    const height = Math.round(screen.y * ratio);
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
    }
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);

    if (input.isKeyPressed('Escape')) return quit();

    if (input.isKeyPressed('F11') || input.isKeyPressed('KeyF')) {
      if (document.fullscreenElement) document.exitFullscreen();
      else document.documentElement.requestFullscreen().catch(() => {});
    }
    const fullscreen = document.fullscreenElement !== null;

    session.poll();
    // take over the assigned team once the game starts
    if (joinedTeam !== session.playerTeam()) {
      joinedTeam = session.playerTeam();
      selectedTeam = joinedTeam;
      selection.clear();
    }

    // 1-4 take control of a team, 0 lets go
    for (const [key, team] of [
      ['Digit1', 0], ['Digit2', 1], ['Digit3', 2], ['Digit4', 3], ['Digit0', null],
    ]) {
      // over the network only the assigned team can be controlled
      const allowed = !session.networked() || team === null || team === joinedTeam;
      if (input.isKeyPressed(key) && allowed && selectedTeam !== team) {
        selectedTeam = team;
        selection.clear();
      }
    }

    // commands every team, which no networked player may
    if (input.isKeyPressed('F1') && !session.networked()) {
      for (const command of changeTask()) session.submit(command);
    }

    minimap.input(camera, mapBorder, input, screen);
    const pointedOnMinimap = minimap.target(input.mouse, mapBorder, screen);

    // from now on orders go to the group as a block
    if (input.isKeyPressed('KeyG')) inFormation = !inFormation;

    // hold B to build walls, V to erase them
    for (const [key, tile] of [['KeyB', Tile.Wall], ['KeyV', Tile.Open]]) {
      if (input.isKeyDown(key) && pointedOnMinimap === null) {
        session.submit(Command.setTile(toSim(camera.screenToWorld(input.mouse, screen)), tile));
      }
    }

    step();

    // left click or drag selects: shift adds, ctrl removes
    // right click orders (shift queues, ctrl attack-moves), E clears the queue
    if (selectedTeam !== null) {
      const team = teams[selectedTeam];
      const mouse = input.mouse;
      const world = camera.screenToWorld(mouse, screen);
      const shift = input.isKeyDown('ShiftLeft') || input.isKeyDown('ShiftRight');
      const ctrl = input.isKeyDown('ControlLeft') || input.isKeyDown('ControlRight');

      if (input.isMousePressed(LEFT) && pointedOnMinimap === null) selection.press(mouse, world);
      if (input.isMouseReleased(LEFT)) {
        const selectMode = shift ? SelectMode.Add : ctrl ? SelectMode.Remove : SelectMode.Replace;
        selection.release(game, team, mouse, world, camera.zoom, selectMode);
      }
      if (input.isMousePressed(RIGHT)) {
        const target = pointedOnMinimap ?? world;
        const recipients = selection.recipients(game, team);
        session.submit(
          Command.order(recipients, toSim(target), {
            append: shift,
            attack: ctrl,
            formation: inFormation,
          }),
        );
      }
      if (input.isKeyPressed('KeyE')) {
        session.submit(Command.clearOrders(selection.recipients(game, team)));
      }
    }

    const boxDrag = selectedTeam !== null && input.isMouseDown(LEFT) && !minimap.held;
    cameraControls.update(
      camera, mapBorder, fullscreen,
      boxDrag || pointedOnMinimap !== null || minimap.held,
      input, screen, frameTime,
    );

    ctx.fillStyle = '#000';
    ctx.fillRect(0, 0, screen.x, screen.y);
    renderer.render(ctx, game, updateManager.getAlpha(), camera, selection.units, screen);
    selection.drawBox(ctx, input.mouse, camera, screen);
    minimap.draw(ctx, game, renderer, camera, mapBorder, screen);

    ctx.font = '18px monospace';
    updateManager.drawProfiler(ctx);
    if (selectedTeam !== null) {
      const n = selection.units.size;
      const count = n > 0 ? `${n} units` : selection.isOrphaned() ? 'none' : 'whole team';
      const [r, g, b] = TEAM_COLORS[selectedTeam];
      ctx.fillStyle = `rgb(${r}, ${g}, ${b})`;
      ctx.fillText(`Selected: ${count}${inFormation ? ', in formation' : ''}`, 22, screen.y - 22);
    }
    // the dead are despawned, so whoever is left is alive
    ctx.fillStyle = '#00e430';
    ctx.fillText(`Alive: ${game.entities.count(Kind.Unit)}`, 12, 42);
    ctx.fillStyle = '#fdf900';
    ctx.fillText(session.status(), 12, 62);

    input.endFrame();
    requestAnimationFrame(frame);
  }

  // A hidden page gets no animation frames, and its timers are throttled. A
  // worker's are not, so a hidden host does not stop the game for everyone
  if (session.networked()) {
    const source = 'setInterval(() => postMessage(0), 25);';
    const worker = new Worker(URL.createObjectURL(new Blob([source], { type: 'text/javascript' })));
    worker.onmessage = () => {
      if (running && document.hidden) step();
    };
  }

  requestAnimationFrame(frame);
}

try {
  start();
} catch (error) {
  console.error(error);
  fail(`${error.message}\n\n${USAGE}`);
}
