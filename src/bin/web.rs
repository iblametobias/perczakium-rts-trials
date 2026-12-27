use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use perczakium_rts_trials::{
    game::{Command, Game, Position, TeamMember},
    map::Tile,
    s,
    sim_math::{SimScalar, SimVec2, TICKS_PER_SECOND},
};

const BASE_WORLD_WIDTH: i32 = 1920;
const BASE_WORLD_HEIGHT: i32 = 1080;
const TILE_SIZE: i32 = 8;
const TEAM_COUNT: usize = 4;
const DEFAULT_UNIT_COUNT: usize = 10_000;
const DEFAULT_MAP_SCALE: usize = 4;
const TASK_ROTATIONS: [[usize; TEAM_COUNT]; TEAM_COUNT] = [
    [0, 1, 2, 3],
    [1, 0, 3, 2],
    [2, 3, 0, 1],
    [3, 2, 1, 0],
];

const INDEX_HTML: &str = r###"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<title>RTS Simulation</title>
<style>
:root { color-scheme: dark; font-family: Inter, ui-sans-serif, system-ui, sans-serif; background: #10161c; color: #e7edf3; }
* { box-sizing: border-box; }
html, body { width: 100%; height: 100%; margin: 0; overflow: hidden; }
body { display: flex; flex-direction: column; }
button { color: #dce5ed; background: #222e39; border: 1px solid #3a4957; border-radius: 6px; padding: 7px 10px; font: inherit; font-size: 12px; cursor: pointer; white-space: nowrap; }
button:hover { background: #2b3a47; }
button:disabled { opacity: .5; cursor: wait; }
button.active { border-color: #e5edf5; background: #344452; box-shadow: inset 0 0 0 1px #e5edf533; }
button[data-team="0"]::before, button[data-team="1"]::before, button[data-team="2"]::before, button[data-team="3"]::before { content: ""; display: inline-block; width: 7px; height: 7px; border-radius: 50%; margin-right: 7px; }
button[data-team="0"]::before { background: #ef4444; }
button[data-team="1"]::before { background: #3b82f6; }
button[data-team="2"]::before { background: #a855f7; }
button[data-team="3"]::before { background: #f8fafc; }
.top-dock { z-index: 2; display: flex; align-items: stretch; gap: 1px; min-height: 66px; padding: 7px 10px; background: #171f28; border-bottom: 1px solid #2b3743; box-shadow: 0 2px 12px #0005; overflow-x: auto; }
.sim-stat { display: flex; flex: 1 0 105px; flex-direction: column; justify-content: center; gap: 3px; min-width: 90px; padding: 2px 13px; border-right: 1px solid #2b3743; }
.sim-stat:last-child { border-right: 0; }
.sim-stat strong { color: #f1f5f9; font-size: 17px; font-weight: 650; font-variant-numeric: tabular-nums; white-space: nowrap; }
.sim-stat span { color: #8494a3; font-size: 9px; font-weight: 700; letter-spacing: .12em; white-space: nowrap; }
main { position: relative; flex: 1; min-height: 0; background: #0c1116; }
canvas { display: block; width: 100%; height: 100%; touch-action: none; cursor: crosshair; }
.bottom-dock { z-index: 2; display: flex; align-items: center; gap: 10px; min-height: 66px; padding: 8px 12px; background: #171f28; border-top: 1px solid #2b3743; box-shadow: 0 -2px 12px #0005; overflow-x: auto; }
.control-group { display: flex; align-items: center; gap: 5px; }
.group-label { align-self: stretch; display: flex; align-items: center; padding-right: 5px; color: #8494a3; font-size: 9px; font-weight: 750; letter-spacing: .1em; white-space: nowrap; }
.dock-divider { flex: 0 0 1px; height: 34px; background: #34414d; }
#selection-count { margin-left: auto; color: #aebbc7; font-size: 11px; font-variant-numeric: tabular-nums; white-space: nowrap; }
#help { position: absolute; z-index: 3; left: 12px; bottom: 12px; max-width: min(660px, calc(100% - 24px)); padding: 10px 38px 10px 12px; border: 1px solid #34414d; border-radius: 7px; background: #111922ed; color: #aebbc7; font-size: 11px; line-height: 1.65; box-shadow: 0 4px 18px #0007; }
#close-help { position: absolute; top: 5px; right: 5px; width: 25px; height: 25px; padding: 0; color: #aebbc7; font-size: 17px; line-height: 1; }
kbd { color: #e3eaf0; background: #273440; border: 1px solid #40505e; border-radius: 3px; padding: 1px 4px; font: inherit; }
#connection { color: #fca5a5; }
@media (max-width: 900px) { .top-dock { min-height: 58px; } .sim-stat { flex: 0 0 108px; padding-inline: 8px; } .sim-stat strong { font-size: 15px; } .bottom-dock { min-height: 62px; gap: 7px; } }
body { position: relative; height: 100vh; height: 100dvh; -webkit-user-select: none; user-select: none; -webkit-touch-callout: none; }
button { touch-action: manipulation; -webkit-tap-highlight-color: transparent; }
#toolbar, #float, .touch-extra, .touch-help, #menu { display: none; }
body.touch button { min-height: 44px; min-width: 44px; }
body.touch button:hover:not(.active) { background: #222e39; }
body.touch #toolbar { display: flex; }
body.touch #float { position: absolute; z-index: 3; top: 8px; right: max(8px, env(safe-area-inset-right)); display: flex; flex-direction: column; align-items: stretch; gap: 8px; }
body.touch .touch-extra, body.touch .touch-help { display: inline-block; }
body.touch .mouse-help { display: none; }
body.touch #help { padding-right: 56px; }
#toolbar { z-index: 4; flex: none; gap: 5px; padding: 6px max(6px, env(safe-area-inset-right)) calc(6px + env(safe-area-inset-bottom)) max(6px, env(safe-area-inset-left)); background: #171f28; border-top: 1px solid #2b3743; }
#toolbar button { flex: 1 1 0; min-width: 0; min-height: 44px; padding-inline: 2px; }
@media (max-width: 700px), (max-height: 500px) {
  .top-dock { min-height: 0; padding: max(4px, env(safe-area-inset-top)) max(4px, env(safe-area-inset-right)) 4px max(4px, env(safe-area-inset-left)); }
  .sim-stat { flex: 1 1 0; min-width: 0; padding: 0 6px; gap: 0; overflow: hidden; }
  .sim-stat:first-child, .sim-stat:last-child { display: none; }
  .sim-stat:nth-child(5) { border-right: 0; }
  .sim-stat strong { font-size: 13px; }
  .sim-stat span { font-size: 8px; letter-spacing: .02em; overflow: hidden; text-overflow: ellipsis; }
  #toolbar { display: flex; }
  body:not(.touch) #toolbar [data-tool] { display: none; }
  #menu { display: block; }
  .bottom-dock { display: none; position: absolute; left: 0; right: 0; bottom: calc(57px + env(safe-area-inset-bottom)); max-height: 60%; overflow-y: auto; flex-direction: column; align-items: stretch; padding: 10px max(10px, env(safe-area-inset-right)) 10px max(10px, env(safe-area-inset-left)); }
  .bottom-dock.open { display: flex; }
  .control-group { flex-wrap: wrap; }
  .group-label { flex-basis: 100%; }
  .dock-divider { display: none; }
  #selection-count { margin-left: 0; }
  #show-help { align-self: flex-start; }
  .touch-extra { display: inline-block; }
}
</style>
</head>
<body>
<header class="top-dock" aria-label="Simulation statistics">
  <div class="sim-stat"><span>SIM TICK</span><strong id="tick-stat">0</strong></div>
  <div class="sim-stat"><span>SIMULATION RATE</span><strong id="rate-stat">-- TPS</strong></div>
  <div class="sim-stat"><span>AVG UPDATE</span><strong id="avg-stat">-- ms</strong></div>
  <div class="sim-stat"><span>PEAK UPDATE (1S)</span><strong id="peak-stat">-- ms</strong></div>
  <div class="sim-stat"><span>ACTIVE UNITS</span><strong id="units-stat">10,000</strong></div>
  <div class="sim-stat"><span>MAP DIMENSIONS</span><strong id="map-stat">1920 × 1080</strong></div>
</header>
<main>
  <canvas id="view"></canvas>
  <div id="float">
    <button type="button" data-mod="add" data-for="select">Add</button>
    <button type="button" data-mod="remove" data-for="select">Remove</button>
    <button type="button" data-mod="queue" data-for="move">Queue</button>
    <button type="button" id="stop-float">Stop</button>
    <button type="button" id="fit">Fit</button>
  </div>
  <div id="help">
    <button id="close-help" type="button" aria-label="Close controls hint" title="Close">×</button>
    <span class="touch-help">Pinch to zoom, drag two fingers to pan. <b>Select</b>: tap a unit or drag a box. <b>Move</b>: tap to order the selection, or the whole team. <b>Wall</b> and <b>Erase</b>: tap or drag to edit.</span>
    <span class="mouse-help"><kbd>1</kbd>–<kbd>4</kbd> control a team, <kbd>0</kbd> observe, <kbd>F1</kbd> cycles team targets. Left-drag selects, <kbd>Shift</kbd> adds, <kbd>Ctrl</kbd> removes. Right-click orders the selection or the whole team. Hold <kbd>Shift</kbd> for queued orders. Hold <kbd>B</kbd> and drag to build walls, <kbd>V</kbd> to erase. Middle-drag pans, wheel zooms.</span>
    <span id="connection"></span>
  </div>
</main>
<nav id="toolbar" aria-label="Touch tools">
  <button type="button" data-tool="pan">Pan</button>
  <button type="button" data-tool="select" class="active">Select</button>
  <button type="button" data-tool="move">Move</button>
  <button type="button" data-tool="wall">Wall</button>
  <button type="button" data-tool="erase">Erase</button>
  <button type="button" id="menu" aria-expanded="false">Menu</button>
</nav>
<footer class="bottom-dock" aria-label="Game controls">
  <section class="control-group" aria-label="Team commands">
    <span class="group-label">COMMAND</span>
    <button data-team="-1">Observe (0)</button>
    <button data-team="0" class="active">1 Red</button>
    <button data-team="1">2 Blue</button>
    <button data-team="2">3 Purple</button>
    <button data-team="3">4 White</button>
    <button id="clear">Stop (E)</button>
    <button id="cycle" class="touch-extra">Next targets</button>
  </section>
  <div class="dock-divider"></div>
  <section class="control-group" aria-label="Unit count">
    <span class="group-label">UNITS</span>
    <button data-units="400">400</button>
    <button data-units="1600">1,600</button>
    <button data-units="10000" class="active">10,000</button>
  </section>
  <div class="dock-divider"></div>
  <section class="control-group" aria-label="Map size">
    <span class="group-label">MAP SIZE</span>
    <button data-map-scale="1" title="Quarter-size map">1x</button>
    <button data-map-scale="2" title="Half-size map">2x</button>
    <button data-map-scale="4" class="active" title="Original map size">4x</button>
    <button data-map-scale="8" title="Double-size map">8x</button>
  </section>
  <div id="selection-count">Selected: 0</div>
  <button id="show-help" type="button" title="Show controls hint">?</button>
</footer>
<script>
(() => {
  'use strict';
  const TILE = 8;
  const COLORS = ['#ef4444', '#3b82f6', '#a855f7', '#f8fafc'];
  const canvas = document.getElementById('view');
  const ctx = canvas.getContext('2d', { alpha: false });
  const connection = document.getElementById('connection');
  const selectionCount = document.getElementById('selection-count');
  let snapshot = null;
  let activeTeam = 0;
  let selected = new Set();
  let currentUnits = 10000;
  let currentMapScale = 4;
  let scenarioBusy = false;
  let zoom = 1;
  let panX = 0, panY = 0;
  let dragStart = null;
  let panStart = null;
  let editMode = null;
  let lastEditedTile = '';
  let tool = 'select';
  let modifier = null;
  let gesture = null;
  const touches = new Map();
  const TAP_SLOP = 10;
  const dock = document.querySelector('.bottom-dock');
  const menuButton = document.getElementById('menu');

  function pixelRatio() {
    return Math.min(window.devicePixelRatio || 1, 2);
  }
  function metrics() {
    const width = canvas.clientWidth, height = canvas.clientHeight;
    const worldWidth = snapshot?.worldWidth ?? 1920;
    const worldHeight = snapshot?.worldHeight ?? 1080;
    const scale = Math.min(width / worldWidth, height / worldHeight) * zoom;
    return { scale, tx: (width - worldWidth * scale) / 2 + panX,
      ty: (height - worldHeight * scale) / 2 + panY };
  }
  function worldAt(x, y) {
    const m = metrics();
    return { x: (x - m.tx) / m.scale, y: (y - m.ty) / m.scale };
  }
  function resize() {
    const dpr = pixelRatio();
    const width = Math.max(1, Math.round(canvas.clientWidth * dpr));
    const height = Math.max(1, Math.round(canvas.clientHeight * dpr));
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
    }
  }
  function render() {
    resize();
    const dpr = pixelRatio();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = '#0c1116';
    ctx.fillRect(0, 0, canvas.clientWidth, canvas.clientHeight);
    if (snapshot) {
      const m = metrics();
      ctx.setTransform(dpr * m.scale, 0, 0, dpr * m.scale, dpr * m.tx, dpr * m.ty);
      ctx.fillStyle = '#1b252d';
      ctx.fillRect(0, 0, snapshot.worldWidth, snapshot.worldHeight);
      const walls = snapshot.walls;
      ctx.fillStyle = '#65727d';
      for (let i = 0; i < walls.length; i++) {
        if (walls.charCodeAt(i) === 49) {
          const x = (i % snapshot.width) * TILE;
          const y = Math.floor(i / snapshot.width) * TILE;
          ctx.fillRect(x, y, TILE, TILE);
        }
      }
      const radius = Math.max(1.65, 0.9 / m.scale);
      const teamPaths = COLORS.map(() => new Path2D());
      const rings = new Path2D();
      const ringRadius = radius + 1.85;
      for (const [id, team, x, y] of snapshot.units) {
        teamPaths[team].moveTo(x + radius, y);
        teamPaths[team].arc(x, y, radius, 0, Math.PI * 2);
        if (selected.has(id)) {
          rings.moveTo(x + ringRadius, y);
          rings.arc(x, y, ringRadius, 0, Math.PI * 2);
        }
      }
      teamPaths.forEach((path, team) => {
        ctx.fillStyle = COLORS[team];
        ctx.fill(path);
      });
      ctx.strokeStyle = '#a3ffb0';
      ctx.lineWidth = Math.max(0.7, Math.min(2, 1.2 / m.scale));
      ctx.stroke(rings);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      if (dragStart) {
        const x = Math.min(dragStart.x, dragStart.currentX);
        const y = Math.min(dragStart.y, dragStart.currentY);
        const w = Math.abs(dragStart.currentX - dragStart.x);
        const h = Math.abs(dragStart.currentY - dragStart.y);
        ctx.fillStyle = '#4ade8030';
        ctx.fillRect(x, y, w, h);
        ctx.strokeStyle = '#4ade80';
        ctx.lineWidth = 1;
        ctx.strokeRect(x, y, w, h);
      }
    }
    requestAnimationFrame(render);
  }
  async function post(path, body) {
    const response = await fetch(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
    if (!response.ok) throw new Error(await response.text());
  }
  function updateStats() {
    if (!snapshot) return;
    document.getElementById('tick-stat').textContent = snapshot.tick.toLocaleString();
    document.getElementById('rate-stat').textContent = `${snapshot.stats.simTps.toFixed(1)} TPS`;
    document.getElementById('avg-stat').textContent = `${snapshot.stats.tickAvgMs.toFixed(2)} ms`;
    document.getElementById('peak-stat').textContent = `${snapshot.stats.tickPeakMs.toFixed(2)} ms`;
    document.getElementById('units-stat').textContent = snapshot.units.length.toLocaleString();
    document.getElementById('map-stat').textContent = `${snapshot.worldWidth.toLocaleString()} × ${snapshot.worldHeight.toLocaleString()}`;
    selectionCount.textContent = `Selected: ${selected.size.toLocaleString()}`;
  }
  function updateSelectionCount() {
    selectionCount.textContent = `Selected: ${selected.size.toLocaleString()}`;
  }
  async function poll() {
    try {
      const response = await fetch('/api/state', { cache: 'no-store' });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      snapshot = await response.json();
      updateStats();
      connection.textContent = '';
    } catch (error) {
      connection.textContent = ` · ${error.message}`;
    }
    window.setTimeout(poll, 100);
  }
  function chooseTeam(team) {
    if (activeTeam !== team) selected.clear();
    activeTeam = team;
    menuButton.textContent = ['Observe', 'Red', 'Blue', 'Purple', 'White'][team + 1];
    menuButton.style.borderColor = team < 0 ? '' : COLORS[team];
    for (const button of document.querySelectorAll('[data-team]')) {
      button.classList.toggle('active', Number(button.dataset.team) === team);
    }
    updateSelectionCount();
  }
  document.querySelectorAll('[data-team]').forEach(button => {
    button.addEventListener('click', () => {
      chooseTeam(Number(button.dataset.team));
      openMenu(false);
    });
  });
  function updateScenarioButtons() {
    for (const button of document.querySelectorAll('[data-units]')) {
      button.classList.toggle('active', Number(button.dataset.units) === currentUnits);
    }
    for (const button of document.querySelectorAll('[data-map-scale]')) {
      button.classList.toggle('active', Number(button.dataset.mapScale) === currentMapScale);
    }
  }
  async function configureScenario() {
    if (scenarioBusy) return;
    scenarioBusy = true;
    const controls = document.querySelectorAll('[data-units], [data-map-scale]');
    controls.forEach(button => button.disabled = true);
    try {
      await post('/api/config', { units: currentUnits, mapScale: currentMapScale });
      selected.clear();
      zoom = 1;
      panX = 0;
      panY = 0;
      dragStart = null;
      panStart = null;
      editMode = null;
      lastEditedTile = '';
      updateSelectionCount();
      connection.textContent = '';
    } catch (error) {
      connection.textContent = ` · ${error.message}`;
    } finally {
      scenarioBusy = false;
      controls.forEach(button => button.disabled = false);
    }
  }
  document.querySelectorAll('[data-units]').forEach(button => {
    button.addEventListener('click', () => {
      currentUnits = Number(button.dataset.units);
      updateScenarioButtons();
      configureScenario();
    });
  });
  document.querySelectorAll('[data-map-scale]').forEach(button => {
    button.addEventListener('click', () => {
      currentMapScale = Number(button.dataset.mapScale);
      updateScenarioButtons();
      configureScenario();
    });
  });
  document.getElementById('close-help').addEventListener('click', () => {
    document.getElementById('help').hidden = true;
  });
  document.getElementById('show-help').addEventListener('click', () => {
    document.getElementById('help').hidden = false;
  });
  function report(error) {
    connection.textContent = ` · ${error.message}`;
  }
  function stopUnits() {
    if (activeTeam < 0) return;
    post('/api/clear', { team: activeTeam, units: [...selected] }).catch(report);
  }
  function cycleTargets() {
    post('/api/cycle', {}).catch(report);
  }
  function orderAt(point, append) {
    if (activeTeam < 0) return;
    const world = worldAt(point.x, point.y);
    post('/api/order', { team: activeTeam, x: world.x, y: world.y, append, units: [...selected] }).catch(report);
  }
  function zoomAt(point, factor) {
    const before = worldAt(point.x, point.y);
    zoom = Math.max(0.2, Math.min(12, zoom * factor));
    const worldWidth = snapshot?.worldWidth ?? 1920;
    const worldHeight = snapshot?.worldHeight ?? 1080;
    const scale = Math.min(canvas.clientWidth / worldWidth, canvas.clientHeight / worldHeight) * zoom;
    panX = point.x - before.x * scale - (canvas.clientWidth - worldWidth * scale) / 2;
    panY = point.y - before.y * scale - (canvas.clientHeight - worldHeight * scale) / 2;
  }
  function fitView() {
    zoom = 1;
    panX = 0;
    panY = 0;
  }
  function openMenu(open) {
    dock.classList.toggle('open', open);
    menuButton.setAttribute('aria-expanded', String(open));
  }
  function updateTouchControls() {
    for (const button of document.querySelectorAll('[data-tool]')) {
      button.classList.toggle('active', button.dataset.tool === tool);
    }
    for (const button of document.querySelectorAll('[data-mod]')) {
      button.hidden = button.dataset.for !== tool;
      button.classList.toggle('active', button.dataset.mod === modifier);
    }
  }
  function enableTouch() {
    document.body.classList.add('touch');
  }
  document.querySelectorAll('[data-tool]').forEach(button => {
    button.addEventListener('click', () => {
      tool = button.dataset.tool;
      modifier = null;
      openMenu(false);
      updateTouchControls();
    });
  });
  document.querySelectorAll('[data-mod]').forEach(button => {
    button.addEventListener('click', () => {
      modifier = modifier === button.dataset.mod ? null : button.dataset.mod;
      updateTouchControls();
    });
  });
  menuButton.addEventListener('click', () => openMenu(!dock.classList.contains('open')));
  document.getElementById('clear').addEventListener('click', stopUnits);
  document.getElementById('stop-float').addEventListener('click', stopUnits);
  document.getElementById('cycle').addEventListener('click', cycleTargets);
  document.getElementById('fit').addEventListener('click', fitView);
  window.matchMedia('(orientation: portrait)').addEventListener('change', fitView);
  if (window.matchMedia('(pointer: coarse)').matches) enableTouch();
  chooseTeam(activeTeam);
  updateTouchControls();
  function pointerPosition(event) {
    const rect = canvas.getBoundingClientRect();
    return { x: event.clientX - rect.left, y: event.clientY - rect.top };
  }
  function editTile(point, mode = editMode) {
    const world = worldAt(point.x, point.y);
    const tx = Math.floor(world.x / TILE), ty = Math.floor(world.y / TILE);
    if (!snapshot || tx < 0 || ty < 0 || tx >= snapshot.width || ty >= snapshot.height) return;
    const key = `${tx},${ty}`;
    if (key === lastEditedTile) return;
    lastEditedTile = key;
    post('/api/tile', { x: world.x, y: world.y, wall: mode === 'wall' }).catch(report);
  }
  // Observers have nothing to select or order, so those tools pan instead.
  function touchTool() {
    return activeTeam < 0 && (tool === 'select' || tool === 'move') ? 'pan' : tool;
  }
  function boxFrom(point) {
    return { ...point, currentX: point.x, currentY: point.y,
      shift: modifier === 'add', ctrl: modifier === 'remove', pickRadius: 24 };
  }
  // At phone zoom a tile is only a pixel or two wide, so fill in the tiles a swipe jumps over.
  function paintLine(from, to, mode) {
    const step = TILE * metrics().scale / 2;
    const steps = Math.max(1, Math.ceil(Math.hypot(to.x - from.x, to.y - from.y) / step));
    for (let i = 0; i <= steps; i++) {
      editTile({ x: from.x + (to.x - from.x) * i / steps, y: from.y + (to.y - from.y) * i / steps }, mode);
    }
  }
  function pinchState() {
    const [a, b] = [...touches.values()];
    return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, distance: Math.max(1, Math.hypot(a.x - b.x, a.y - b.y)) };
  }
  function touchDown(event, point) {
    enableTouch();
    openMenu(false);
    canvas.setPointerCapture(event.pointerId);
    touches.set(event.pointerId, point);
    if (touches.size === 1) {
      gesture = { type: 'one', id: event.pointerId, start: point, last: point, moved: false };
    } else if (touches.size === 2) {
      // A second finger turns the gesture into a pinch, so nothing gets selected or ordered.
      dragStart = null;
      lastEditedTile = '';
      gesture = { type: 'pinch', ...pinchState() };
    }
  }
  function touchMove(event, point) {
    if (!touches.has(event.pointerId)) return;
    touches.set(event.pointerId, point);
    if (gesture?.type === 'pinch' && touches.size >= 2) {
      const next = pinchState();
      zoomAt(gesture, next.distance / gesture.distance);
      panX += next.x - gesture.x;
      panY += next.y - gesture.y;
      Object.assign(gesture, next);
      return;
    }
    if (gesture?.type !== 'one' || gesture.id !== event.pointerId) return;
    const current = touchTool();
    if (!gesture.moved) {
      if (Math.hypot(point.x - gesture.start.x, point.y - gesture.start.y) < TAP_SLOP) return;
      gesture.moved = true;
      if (current === 'select') dragStart = boxFrom(gesture.start);
    }
    if (current === 'pan') {
      panX += point.x - gesture.last.x;
      panY += point.y - gesture.last.y;
    } else if (current === 'wall' || current === 'erase') {
      paintLine(gesture.last, point, current);
    } else if (dragStart) {
      dragStart.currentX = point.x;
      dragStart.currentY = point.y;
    }
    gesture.last = point;
  }
  function touchUp(event, point) {
    if (!touches.delete(event.pointerId)) return;
    if (gesture?.type === 'one' && gesture.id === event.pointerId) {
      const current = touchTool();
      if (current === 'select') {
        if (!gesture.moved) dragStart = boxFrom(point);
        finishSelection(point);
      } else if (!gesture.moved && current === 'move') {
        orderAt(point, modifier === 'queue');
      } else if (!gesture.moved && (current === 'wall' || current === 'erase')) {
        lastEditedTile = '';
        editTile(point, current);
      }
      lastEditedTile = '';
    }
    gesture = touches.size ? { type: 'done' } : null;
  }
  canvas.addEventListener('contextmenu', event => event.preventDefault());
  canvas.addEventListener('pointerdown', event => {
    const point = pointerPosition(event);
    if (event.pointerType !== 'mouse') {
      event.preventDefault();
      touchDown(event, point);
      return;
    }
    openMenu(false);
    if (event.button === 1) {
      panStart = { x: point.x, y: point.y, panX, panY };
      canvas.setPointerCapture(event.pointerId);
      event.preventDefault();
      return;
    }
    if (event.button === 0 && editMode) {
      lastEditedTile = '';
      editTile(point);
      canvas.setPointerCapture(event.pointerId);
      return;
    }
    if (event.button === 0 && activeTeam >= 0) {
      dragStart = { ...point, currentX: point.x, currentY: point.y, shift: event.shiftKey, ctrl: event.ctrlKey };
      canvas.setPointerCapture(event.pointerId);
    }
    if (event.button === 2) orderAt(point, event.shiftKey);
  });
  canvas.addEventListener('pointermove', event => {
    const point = pointerPosition(event);
    if (event.pointerType !== 'mouse') return touchMove(event, point);
    if (panStart) {
      panX = panStart.panX + point.x - panStart.x;
      panY = panStart.panY + point.y - panStart.y;
    }
    if (dragStart) {
      dragStart.currentX = point.x;
      dragStart.currentY = point.y;
    }
    if (editMode && (event.buttons & 1)) editTile(point);
  });
  function finishSelection(point) {
    if (!snapshot || activeTeam < 0 || !dragStart) return;
    const start = dragStart;
    dragStart = null;
    const dx = point.x - start.x, dy = point.y - start.y;
    const additive = start.shift || start.ctrl;
    if (Math.hypot(dx, dy) >= 4) {
      const a = worldAt(start.x, start.y), b = worldAt(point.x, point.y);
      const minX = Math.min(a.x, b.x), maxX = Math.max(a.x, b.x);
      const minY = Math.min(a.y, b.y), maxY = Math.max(a.y, b.y);
      const hits = snapshot.units.filter(unit => unit[1] === activeTeam && unit[2] >= minX && unit[2] <= maxX && unit[3] >= minY && unit[3] <= maxY).map(unit => unit[0]);
      if (!additive) selected.clear();
      for (const id of hits) start.ctrl ? selected.delete(id) : selected.add(id);
      updateSelectionCount();
    } else {
      let hit = null, best = (start.pickRadius ?? 11) ** 2;
      for (const unit of snapshot.units) {
        if (unit[1] !== activeTeam) continue;
        const sx = unit[2] * metrics().scale + metrics().tx;
        const sy = unit[3] * metrics().scale + metrics().ty;
        const distance = (sx - point.x) ** 2 + (sy - point.y) ** 2;
        if (distance < best) { best = distance; hit = unit[0]; }
      }
      if (!additive) selected.clear();
      if (hit !== null) start.ctrl ? selected.delete(hit) : selected.add(hit);
      updateSelectionCount();
    }
  }
  canvas.addEventListener('pointerup', event => {
    const point = pointerPosition(event);
    if (event.pointerType !== 'mouse') return touchUp(event, point);
    if (event.button === 1) panStart = null;
    if (event.button === 0 && dragStart) finishSelection(point);
    if (event.button === 0) lastEditedTile = '';
  });
  canvas.addEventListener('pointercancel', event => {
    touches.delete(event.pointerId);
    gesture = touches.size ? { type: 'done' } : null;
    dragStart = null;
    panStart = null;
  });
  canvas.addEventListener('wheel', event => {
    event.preventDefault();
    zoomAt(pointerPosition(event), Math.exp(-event.deltaY * 0.001));
  }, { passive: false });
  window.addEventListener('keydown', event => {
    if (event.repeat) return;
    if (event.key >= '1' && event.key <= '4') chooseTeam(Number(event.key) - 1);
    else if (event.key === '0') chooseTeam(-1);
    else if (event.key.toLowerCase() === 'b') editMode = 'wall';
    else if (event.key.toLowerCase() === 'v') editMode = 'erase';
    else if (event.key === 'F1') {
      event.preventDefault();
      cycleTargets();
    }
    else if (event.key.toLowerCase() === 'e') stopUnits();
  });
  window.addEventListener('keyup', event => {
    if (['b', 'v'].includes(event.key.toLowerCase())) { editMode = null; lastEditedTile = ''; }
  });
  window.addEventListener('blur', () => {
    editMode = null;
    panStart = null;
    dragStart = null;
    gesture = null;
    touches.clear();
  });
  poll();
  render();
})();
</script>
</body>
</html>"###;

struct SimulationMetrics {
    window_started: Instant,
    ticks_in_window: u32,
    update_time_ms: f64,
    peak_update_ms: f64,
    sim_tps: f64,
    tick_avg_ms: f64,
    tick_peak_ms: f64,
}

impl SimulationMetrics {
    fn new() -> Self {
        Self {
            window_started: Instant::now(),
            ticks_in_window: 0,
            update_time_ms: 0.0,
            peak_update_ms: 0.0,
            sim_tps: 0.0,
            tick_avg_ms: 0.0,
            tick_peak_ms: 0.0,
        }
    }

    fn record_tick(&mut self, elapsed: Duration) {
        let update_ms = elapsed.as_secs_f64() * 1000.0;
        self.ticks_in_window += 1;
        self.update_time_ms += update_ms;
        self.peak_update_ms = self.peak_update_ms.max(update_ms);

        let now = Instant::now();
        let window_seconds = now.duration_since(self.window_started).as_secs_f64();
        if window_seconds >= 1.0 {
            self.sim_tps = self.ticks_in_window as f64 / window_seconds;
            self.tick_avg_ms = self.update_time_ms / self.ticks_in_window as f64;
            self.tick_peak_ms = self.peak_update_ms;
            self.window_started = now;
            self.ticks_in_window = 0;
            self.update_time_ms = 0.0;
            self.peak_update_ms = 0.0;
        }
    }
}

struct ServerState {
    game: Game,
    teams: [hecs::Entity; TEAM_COUNT],
    positions: [SimVec2; TEAM_COUNT],
    task_index: usize,
    unit_entities: Vec<hecs::Entity>,
    unit_teams: Vec<usize>,
    unit_ids: HashMap<hecs::Entity, u32>,
    world_width: i32,
    world_height: i32,
    metrics: SimulationMetrics,
}

fn map_dimensions(map_scale: usize) -> (i32, i32) {
    // The labels describe total map area relative to the 1x quarter-size map.
    match map_scale {
        1 => (960, 544),
        2 => (1360, 768),
        4 => (BASE_WORLD_WIDTH, BASE_WORLD_HEIGHT),
        8 => (2720, 1528),
        _ => unreachable!("map scale is validated by the API"),
    }
}

fn scaled_coordinate(value: i32, actual_size: i32, base_size: i32) -> i32 {
    ((value as f64 * actual_size as f64 / base_size as f64).round() as i32)
        .clamp(0, actual_size)
}

fn create_state(total_units: usize, map_scale: usize) -> ServerState {
    let (world_width, world_height) = map_dimensions(map_scale);
    let border = SimVec2::from_ints(world_width, world_height);
    let mut game = Game::new(border);

    for (min_x, min_y, max_x, max_y) in [
        (944, 272, 976, 808),
        (400, 528, 760, 552),
        (1160, 528, 1520, 552),
    ] {
        let min = SimVec2::from_ints(
            scaled_coordinate(min_x, world_width, BASE_WORLD_WIDTH),
            scaled_coordinate(min_y, world_height, BASE_WORLD_HEIGHT),
        );
        let max = SimVec2::from_ints(
            scaled_coordinate(max_x, world_width, BASE_WORLD_WIDTH),
            scaled_coordinate(max_y, world_height, BASE_WORLD_HEIGHT),
        );
        game.map.fill_rect(min, max, Tile::Wall);
    }

    let teams: [hecs::Entity; TEAM_COUNT] = std::array::from_fn(|_| game.spawn_team());
    let units_per_team = i32::try_from(total_units / TEAM_COUNT).expect("unit count fits i32");
    let mut unit_entities = Vec::with_capacity(total_units);
    let mut unit_teams = Vec::with_capacity(total_units);
    let mut unit_ids = HashMap::with_capacity(total_units);
    let spacing = s!(4);
    let width = units_per_team.isqrt();
    let height = units_per_team / width;
    let block_center = SimVec2::from_ints(width - 1, height - 1) * spacing / s!(2);
    let pos = SimVec2::from_ints(
        scaled_coordinate(240, world_width, BASE_WORLD_WIDTH),
        scaled_coordinate(240, world_height, BASE_WORLD_HEIGHT),
    );
    let positions = [
        pos,
        border - pos,
        SimVec2::new(pos.x, border.y - pos.y),
        SimVec2::new(border.x - pos.x, pos.y),
    ];

    for team in 0..TEAM_COUNT {
        for i in 0..units_per_team {
            let position = SimVec2::from_ints(i % width, i / width) * spacing - block_center
                + positions[team];
            let entity = game.spawn_unit(position, TeamMember(teams[team]));
            let id = unit_entities.len() as u32;
            unit_entities.push(entity);
            unit_teams.push(team);
            unit_ids.insert(entity, id);
        }
    }

    // Match the desktop demo's first F1 task cycle.
    for team in 0..TEAM_COUNT {
        game.queue_next_command(Command::SetTeamTask {
            team: teams[team],
            destination: positions[TASK_ROTATIONS[1][team]],
        })
        .expect("queue initial team task");
    }

    eprintln!(
        "Web server simulation: {} units on a {}x{} map",
        unit_entities.len(), world_width, world_height
    );
    ServerState {
        game,
        teams,
        positions,
        task_index: 1,
        unit_entities,
        unit_teams,
        unit_ids,
        world_width,
        world_height,
        metrics: SimulationMetrics::new(),
    }
}

fn snapshot_json(state: &mut ServerState) -> String {
    let tiles = &state.game.map.tiles;
    let dimensions = tiles.get_size();
    let mut walls = String::with_capacity(tiles.get_tile_count());
    for tile in tiles {
        walls.push(if *tile == Tile::Wall { '1' } else { '0' });
    }

    let mut units = Vec::with_capacity(state.unit_entities.len());
    for (entity, position) in state
        .game
        .entities
        .query_mut::<(hecs::Entity, &Position)>()
    {
        let Some(&id) = state.unit_ids.get(&entity) else {
            continue;
        };
        let team = state.unit_teams[id as usize];
        units.push((
            id,
            team,
            position.0.x.to_num::<f32>(),
            position.0.y.to_num::<f32>(),
        ));
    }
    units.sort_unstable_by_key(|unit| unit.0);

    let mut json = String::with_capacity(units.len() * 48 + walls.len() + 256);
    use std::fmt::Write as FmtWrite;
    let _ = write!(
        json,
        "{{\"tick\":{},\"width\":{},\"height\":{},\"worldWidth\":{},\"worldHeight\":{},\"stats\":{{\"simTps\":{:.2},\"tickAvgMs\":{:.3},\"tickPeakMs\":{:.3}}},\"walls\":\"{}\",\"units\":[",
        state.game.current_tick(),
        dimensions.x,
        dimensions.y,
        state.world_width,
        state.world_height,
        state.metrics.sim_tps,
        state.metrics.tick_avg_ms,
        state.metrics.tick_peak_ms,
        walls
    );
    for (index, (id, team, x, y)) in units.into_iter().enumerate() {
        if index != 0 {
            json.push(',');
        }
        let _ = write!(json, "[{id},{team},{x:.3},{y:.3}]");
    }
    json.push_str("]}");
    json
}

fn field_value<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    body.split_once(&needle)?.1.split_once(':').map(|(_, value)| value.trim_start())
}

fn number_field(body: &str, key: &str) -> Result<f64, String> {
    let value = field_value(body, key).ok_or_else(|| format!("missing field '{key}'"))?;
    let end = value
        .find(|character: char| {
            !(character.is_ascii_digit() || matches!(character, '+' | '-' | '.' | 'e' | 'E'))
        })
        .unwrap_or(value.len());
    value[..end]
        .parse::<f64>()
        .map_err(|_| format!("invalid number in '{key}'"))
}

fn integer_field(body: &str, key: &str) -> Result<usize, String> {
    let value = field_value(body, key).ok_or_else(|| format!("missing field '{key}'"))?;
    let end = value
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(value.len());
    value[..end]
        .parse::<usize>()
        .map_err(|_| format!("invalid integer in '{key}'"))
}

fn bool_field(body: &str, key: &str) -> Result<bool, String> {
    let value = field_value(body, key).ok_or_else(|| format!("missing field '{key}'"))?;
    if value.starts_with("true") {
        Ok(true)
    } else if value.starts_with("false") {
        Ok(false)
    } else {
        Err(format!("invalid boolean in '{key}'"))
    }
}

fn ids_field(body: &str) -> Result<Vec<usize>, String> {
    let value = field_value(body, "units").ok_or_else(|| "missing field 'units'".to_owned())?;
    let array = value
        .strip_prefix('[')
        .ok_or_else(|| "'units' must be an array".to_owned())?;
    let end = array
        .find(']')
        .ok_or_else(|| "unterminated 'units' array".to_owned())?;
    let values = array[..end].trim();
    if values.is_empty() {
        return Ok(Vec::new());
    }
    values
        .split(',')
        .map(|value| {
            value
                .trim()
                .parse::<usize>()
                .map_err(|_| "invalid unit id".to_owned())
        })
        .collect()
}

fn world_position(body: &str, world_width: i32, world_height: i32) -> Result<SimVec2, String> {
    let x = number_field(body, "x")?;
    let y = number_field(body, "y")?;
    if !x.is_finite() || !y.is_finite() {
        return Err("coordinates must be finite".to_owned());
    }
    let x = (x as f32).clamp(0.0, world_width as f32);
    let y = (y as f32).clamp(0.0, world_height as f32);
    Ok(SimVec2::new(
        SimScalar::strict_from_num(x),
        SimScalar::strict_from_num(y),
    ))
}

fn selected_entities(state: &ServerState, team: usize, ids: &[usize]) -> Vec<hecs::Entity> {
    if ids.is_empty() {
        return state
            .unit_entities
            .iter()
            .zip(&state.unit_teams)
            .filter_map(|(&entity, &unit_team)| (unit_team == team).then_some(entity))
            .collect();
    }
    ids.iter()
        .filter_map(|&id| {
            (state.unit_teams.get(id) == Some(&team))
                .then(|| state.unit_entities.get(id).copied())
                .flatten()
        })
        .collect()
}

fn handle_api(path: &str, body: &str, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
    let mut state = state.lock().map_err(|_| "simulation state lock poisoned".to_owned())?;
    match path {
        "/api/config" => {
            let total_units = integer_field(body, "units")?;
            let map_scale = integer_field(body, "mapScale")?;
            if ![400, 1600, 10_000].contains(&total_units) {
                return Err("units must be 400, 1600, or 10000".to_owned());
            }
            if ![1, 2, 4, 8].contains(&map_scale) {
                return Err("mapScale must be 1, 2, 4, or 8".to_owned());
            }
            *state = create_state(total_units, map_scale);
            Ok("{\"ok\":true}".to_owned())
        }
        "/api/order" => {
            let team = integer_field(body, "team")?;
            if team >= TEAM_COUNT {
                return Err("team must be between 0 and 3".to_owned());
            }
            let destination = world_position(body, state.world_width, state.world_height)?;
            let append = bool_field(body, "append")?;
            let ids = ids_field(body)?;
            let units = selected_entities(&state, team, &ids);
            state
                .game
                .queue_next_command(Command::Order {
                    units,
                    destination,
                    append,
                })
                .map_err(|error| error.to_string())?;
            Ok("{\"ok\":true}".to_owned())
        }
        "/api/cycle" => {
            state.task_index = (state.task_index + 1) % TEAM_COUNT;
            for team in 0..TEAM_COUNT {
                let team_entity = state.teams[team];
                let destination = state.positions[TASK_ROTATIONS[state.task_index][team]];
                state
                    .game
                    .queue_next_command(Command::SetTeamTask {
                        team: team_entity,
                        destination,
                    })
                    .map_err(|error| error.to_string())?;
            }
            Ok("{\"ok\":true}".to_owned())
        }
        "/api/tile" => {
            let position = world_position(body, state.world_width, state.world_height)?;
            let tile = if bool_field(body, "wall")? {
                Tile::Wall
            } else {
                Tile::Open
            };
            state
                .game
                .queue_next_command(Command::SetTile { position, tile })
                .map_err(|error| error.to_string())?;
            Ok("{\"ok\":true}".to_owned())
        }
        "/api/clear" => {
            let team = integer_field(body, "team")?;
            if team >= TEAM_COUNT {
                return Err("team must be between 0 and 3".to_owned());
            }
            let ids = ids_field(body)?;
            let units = selected_entities(&state, team, &ids);
            state
                .game
                .queue_next_command(Command::ClearOrders { units })
                .map_err(|error| error.to_string())?;
            Ok("{\"ok\":true}".to_owned())
        }
        _ => Err("unknown API endpoint".to_owned()),
    }
}

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()
}

fn serve_connection(mut stream: TcpStream, state: Arc<Mutex<ServerState>>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(usize::MAX);
            }
        }
    }
    if content_length > 64 * 1024 {
        return write_response(&mut stream, "413 Payload Too Large", "text/plain; charset=utf-8", b"request body too large");
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body)?;
    drop(reader);

    match (method, path) {
        ("GET", "/") => write_response(
            &mut stream,
            "200 OK",
            "text/html; charset=utf-8",
            INDEX_HTML.as_bytes(),
        ),
        ("GET", "/api/state") => {
            let result = state
                .lock()
                .map(|mut state| snapshot_json(&mut state))
                .unwrap_or_else(|_| "{\"error\":\"simulation state lock poisoned\"}".to_owned());
            write_response(&mut stream, "200 OK", "application/json; charset=utf-8", result.as_bytes())
        }
        ("POST", path) if path.starts_with("/api/") => {
            let body = String::from_utf8_lossy(&body);
            match handle_api(path, &body, &state) {
                Ok(result) => write_response(&mut stream, "200 OK", "application/json; charset=utf-8", result.as_bytes()),
                Err(error) => {
                    let escaped = error.replace('\\', "\\\\").replace('"', "\\\"");
                    let result = format!("{{\"error\":\"{escaped}\"}}");
                    write_response(&mut stream, "400 Bad Request", "application/json; charset=utf-8", result.as_bytes())
                }
            }
        }
        ("OPTIONS", _) => write_response(&mut stream, "204 No Content", "text/plain", b""),
        _ => write_response(&mut stream, "404 Not Found", "text/plain; charset=utf-8", b"not found"),
    }
}

fn main() -> std::io::Result<()> {
    let mut bind = "127.0.0.1:8080".to_owned();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--help" || arg == "-h" {
            println!("Usage: cargo run --release --bin web -- [--bind ADDRESS]\nDefault address: 127.0.0.1:8080");
            return Ok(());
        }
        if arg == "--bind" {
            bind = args.next().unwrap_or_else(|| "127.0.0.1:8080".to_owned());
        } else if let Some(value) = arg.strip_prefix("--bind=") {
            bind = value.to_owned();
        }
    }

    let state = Arc::new(Mutex::new(create_state(DEFAULT_UNIT_COUNT, DEFAULT_MAP_SCALE)));
    let simulation_state = Arc::clone(&state);
    thread::spawn(move || {
        let tick_duration = Duration::from_secs_f64(1.0 / TICKS_PER_SECOND as f64);
        let mut deadline = Instant::now();
        loop {
            match simulation_state.lock() {
                Ok(mut state) => {
                    let tick_started = Instant::now();
                    state.game.update();
                    state.metrics.record_tick(tick_started.elapsed());
                }
                Err(_) => return,
            }
            deadline += tick_duration;
            let now = Instant::now();
            if deadline > now {
                thread::sleep(deadline - now);
            } else {
                deadline = now;
            }
        }
    });

    let listener = TcpListener::bind(bind.as_str())?;
    let browser_address = if bind.starts_with("0.0.0.0:") {
        bind.replacen("0.0.0.0", "127.0.0.1", 1)
    } else {
        bind.clone()
    };
    println!("RTS browser viewer: http://{browser_address}");
    println!("Listening on {bind}. Press Ctrl+C to stop.");
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let state = Arc::clone(&state);
                thread::spawn(move || {
                    if let Err(error) = serve_connection(stream, state) {
                        eprintln!("HTTP connection failed: {error}");
                    }
                });
            }
            Err(error) => eprintln!("HTTP accept failed: {error}"),
        }
    }
    Ok(())
}
