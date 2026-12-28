// Draws the game on a 2D canvas. Reads the simulation, never writes to it.
import { ONE } from './sim_math.js';
import { TILE_SIZE } from './map.js';
import { Kind } from './game/world.js';
import { toSim, toScreen } from './presentation.js';

const CIRCLE_TEXTURE_SIZE = 32;
const SELECTION_COLOR = [0, 227, 48];
const WHITE = [255, 255, 255];
/** A narrower health bar can't be read */
const MIN_BAR_WIDTH = 6;
const BAR_BACKGROUND = 'rgba(0, 0, 0, 0.8)';

const css = ([r, g, b]) => `rgb(${r}, ${g}, ${b})`;

/** Green when whole, through yellow to red */
export function healthColor(left) {
  const channel = (v) => Math.min(Math.max(2 * v, 0), 1);
  return [channel(1 - left) * 255, channel(left) * 255, 0];
}

export class Renderer {
  colors = new Map();
  /** One antialiased disc per colour */
  discs = new Map();
  /** x, y, radius and health left of each bar this frame */
  bars = [];

  setTeamColor(team, color) {
    this.colors.set(team, color);
  }

  teamColor(team) {
    return this.colors.get(team) ?? WHITE;
  }

  disc(color) {
    let disc = this.discs.get(color);
    if (!disc) {
      disc = document.createElement('canvas');
      disc.width = disc.height = CIRCLE_TEXTURE_SIZE;
      const ctx = disc.getContext('2d');
      const half = CIRCLE_TEXTURE_SIZE / 2;
      ctx.fillStyle = css(color);
      ctx.beginPath();
      ctx.arc(half, half, half - 0.5, 0, 2 * Math.PI);
      ctx.fill();
      this.discs.set(color, disc);
    }
    return disc;
  }

  render(ctx, game, alpha, camera, selected, screen) {
    // off screen things are not worth a draw call
    const visible = (p, r) => p.x >= -r && p.y >= -r && p.x <= screen.x + r && p.y <= screen.y + r;

    const { tiles } = game.map;
    const side = (TILE_SIZE / ONE) * camera.zoom;
    const first = tiles.positionToTile(toSim(camera.screenToWorld({ x: 0, y: 0 }, screen)));
    const last = tiles.positionToTile(toSim(camera.screenToWorld(screen, screen)));
    ctx.fillStyle = '#828282';
    for (let y = Math.max(first.y, 0); y <= Math.min(last.y, tiles.size.y - 1); y++) {
      for (let x = Math.max(first.x, 0); x <= Math.min(last.x, tiles.size.x - 1); x++) {
        if (!game.map.isWall(x, y)) continue;
        const p = camera.worldToScreen(toScreen(tiles.tileToPosition(x, y)), screen);
        // a hair larger, so antialiasing leaves no seams between tiles
        ctx.fillRect(p.x, p.y, side + 0.5, side + 0.5);
      }
    }

    const w = game.entities;
    const at = (id) =>
      camera.worldToScreen(
        {
          x: (w.prevX[id] + (w.px[id] - w.prevX[id]) * alpha) / ONE,
          y: (w.prevY[id] + (w.py[id] - w.prevY[id]) * alpha) / ONE,
        },
        screen,
      );
    const draw = (color, p, r) => ctx.drawImage(this.disc(color), p.x - r, p.y - r, 2 * r, 2 * r);

    // rings go under all units, so they never cover a neighbour
    for (const unit of selected) {
      const id = w.id(unit);
      if (id < 0) continue;
      const r = (w.radius[id] / ONE) * camera.zoom;
      const p = at(id);
      const ring = Math.max(r * 1.4, r + 1.5);
      if (visible(p, ring)) draw(SELECTION_COLOR, p, ring);
    }

    const bars = this.bars;
    bars.length = 0;
    for (let id = 0; id < w.length; id++) {
      if (w.kind[id] !== Kind.Unit) continue;
      const p = at(id);
      const r = (w.radius[id] / ONE) * camera.zoom;
      // a bar reaches a little above its unit
      if (!visible(p, 2 * r)) continue;

      draw(this.teamColor(w.team[id]), p, r);

      if (w.health[id] < w.maxHealth[id] && 2 * r >= MIN_BAR_WIDTH) {
        bars.push(p.x, p.y, r, w.health[id] / w.maxHealth[id]);
      }
    }

    // after every unit, so a neighbour never covers a bar
    for (let i = 0; i < bars.length; i += 4) {
      const [x, y, r, left] = [bars[i], bars[i + 1], bars[i + 2], bars[i + 3]];
      const width = 2 * r;
      const height = Math.min(Math.max(0.4 * r, 2), 5);
      const cx = x - r;
      const cy = y - (r + height + 1);
      ctx.fillStyle = BAR_BACKGROUND;
      ctx.fillRect(cx, cy, width, height);
      ctx.fillStyle = css(healthColor(left));
      ctx.fillRect(cx, cy, width * left, height);
    }
  }
}
