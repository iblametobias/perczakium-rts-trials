// Overview in the bottom right corner. Presentation only
import { ONE } from './sim_math.js';
import { TILE_SIZE, Tile } from './map.js';
import { Kind } from './game/world.js';

/** Below the edge pan zone's reach, so the two don't overlap */
export const MARGIN = 10;
/** Seconds between redraws of the contents */
const REFRESH = 0.1;
/** Side in pixels of a unit's dot */
const DOT = 2;
const BACKGROUND = [20, 20, 20];
const WALL = [130, 130, 130];

const clamp = (v, lo, hi) => Math.min(Math.max(v, lo), hi);

/** Where the minimap sits, with the map's aspect ratio */
export function layout(screen, map) {
  const width = clamp(screen.x * 0.18, 160, 320);
  const scale = Math.min(width / map.x, (screen.y * 0.3) / map.y);
  const w = Math.max(Math.round(map.x * scale), 1);
  const h = Math.max(Math.round(map.y * scale), 1);
  return { x: screen.x - w - MARGIN, y: screen.y - h - MARGIN, w, h };
}

export const contains = (r, p) => p.x >= r.x && p.x < r.x + r.w && p.y >= r.y && p.y < r.y + r.h;

/** World position under a point of the minimap, kept on the map */
export const toWorld = (rect, map, point) => ({
  x: clamp(((point.x - rect.x) / rect.w) * map.x, 0, map.x),
  y: clamp(((point.y - rect.y) / rect.h) * map.y, 0, map.y),
});

export const fromWorld = (rect, map, world) => ({
  x: rect.x + (world.x / map.x) * rect.w,
  y: rect.y + (world.y / map.y) * rect.h,
});

export class Minimap {
  cache = null;
  refreshed = 0;
  /** The left button went down on the minimap and is still held */
  held = false;

  /** Moves the camera while the minimap is clicked or dragged */
  input(camera, map, input, screen) {
    const rect = layout(screen, map);
    if (input.isMousePressed(0)) this.held = contains(rect, input.mouse);
    if (this.held) {
      camera.position = toWorld(rect, map, input.mouse);
      this.held = input.isMouseDown(0);
    }
  }

  /** World position the pointer stands for, or null if it is not over the minimap */
  target(point, map, screen) {
    const rect = layout(screen, map);
    return contains(rect, point) ? toWorld(rect, map, point) : null;
  }

  draw(ctx, game, renderer, camera, map, screen) {
    const rect = layout(screen, map);
    const resized = !this.cache || this.cache.canvas.width !== rect.w || this.cache.canvas.height !== rect.h;
    if (resized) {
      const canvas = document.createElement('canvas');
      canvas.width = rect.w;
      canvas.height = rect.h;
      const context = canvas.getContext('2d');
      this.cache = { canvas, context, image: context.createImageData(rect.w, rect.h) };
    }

    const now = performance.now() / 1000;
    if (resized || now - this.refreshed >= REFRESH) {
      this.refreshed = now;
      paint(this.cache.image, game, renderer, map);
      this.cache.context.putImageData(this.cache.image, 0, 0);
    }

    ctx.drawImage(this.cache.canvas, rect.x, rect.y, rect.w, rect.h);
    ctx.strokeStyle = '#828282';
    ctx.lineWidth = 4;
    ctx.strokeRect(rect.x - 2, rect.y - 2, rect.w + 4, rect.h + 4);

    // the part of the view that is on the map
    const corner = (p) => {
      const world = camera.screenToWorld(p, screen);
      return fromWorld(rect, map, { x: clamp(world.x, 0, map.x), y: clamp(world.y, 0, map.y) });
    };
    const min = corner({ x: 0, y: 0 });
    const max = corner(screen);
    ctx.strokeStyle = '#fdf900';
    ctx.lineWidth = 2;
    ctx.strokeRect(min.x, min.y, max.x - min.x, max.y - min.y);
  }
}

/** One image instead of tens of thousands of shapes */
function paint(image, game, renderer, map) {
  const { width, height, data } = image;
  const sx = width / map.x;
  const sy = height / map.y;
  const fill = (x0, y0, x1, y1, [r, g, b]) => {
    const right = Math.min(Math.trunc(x1), width);
    const bottom = Math.min(Math.trunc(y1), height);
    for (let y = Math.max(Math.trunc(y0), 0); y < bottom; y++) {
      for (let x = Math.max(Math.trunc(x0), 0); x < right; x++) {
        const i = (y * width + x) * 4;
        data[i] = r;
        data[i + 1] = g;
        data[i + 2] = b;
        data[i + 3] = 255;
      }
    }
  };

  fill(0, 0, width, height, BACKGROUND);

  const tile = TILE_SIZE / ONE;
  const { tiles } = game.map;
  for (let i = 0; i < tiles.tileCount; i++) {
    if (tiles.tiles[i] !== Tile.Wall) continue;
    const p = tiles.indexToPosition(i);
    const x = (p.x / ONE) * sx;
    const y = (p.y / ONE) * sy;
    fill(x, y, Math.ceil(x + tile * sx), Math.ceil(y + tile * sy), WALL);
  }

  const w = game.entities;
  for (let id = 0; id < w.length; id++) {
    if (w.kind[id] !== Kind.Unit) continue;
    // units on the far border still get a whole dot
    const x = Math.min(Math.floor((w.px[id] / ONE) * sx), width - DOT);
    const y = Math.min(Math.floor((w.py[id] / ONE) * sy), height - DOT);
    fill(x, y, x + DOT, y + DOT, renderer.teamColor(w.team[id]));
  }
}
