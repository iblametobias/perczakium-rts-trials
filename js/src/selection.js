// Units picked by the player. Not part of the simulation
import { toSim, toSimScalar } from './presentation.js';

/** Mouse travel in pixels before a click turns into a box */
const DRAG_THRESHOLD = 4;
/** How close in pixels a click has to be to a unit */
const PICK_PIXELS = 6;

export const SelectMode = Object.freeze({ Replace: 0, Add: 1, Remove: 2 });

const travel = (a, b) => Math.hypot(a.x - b.x, a.y - b.y);

export class Selection {
  units = new Set();
  drag = null;
  /** Every selected unit died, and the player has not selected anything since */
  orphaned = false;

  press(screen, world) {
    this.drag = { screen, world };
  }

  /** Selects what was clicked or boxed since `press` */
  release(game, team, screen, world, zoom, mode) {
    const drag = this.drag;
    this.drag = null;
    if (!drag) return;
    this.orphaned = false;

    let picked;
    if (travel(drag.screen, screen) < DRAG_THRESHOLD) {
      const unit = game.unitAt(team, toSim(world), toSimScalar(PICK_PIXELS / zoom));
      picked = unit === null ? [] : [unit];
    } else {
      picked = game.unitsIn(team, toSim(drag.world), toSim(world));
    }

    if (mode === SelectMode.Replace) this.units = new Set(picked);
    else if (mode === SelectMode.Add) for (const unit of picked) this.units.add(unit);
    else for (const unit of picked) this.units.delete(unit);
  }

  clear() {
    this.units.clear();
    this.drag = null;
    this.orphaned = false;
  }

  /** Drops dead units. Call after the game has advanced */
  prune(game) {
    if (this.units.size === 0) return;
    for (const unit of this.units) if (!game.entities.contains(unit)) this.units.delete(unit);
    this.orphaned = this.units.size === 0;
  }

  /** Whether the selection was emptied by deaths, so orders go to no one */
  isOrphaned() {
    return this.orphaned;
  }

  /**
   * Who an order goes to: the selection, or the whole team if nothing is
   * selected. No one if the selected units have all died
   */
  recipients(game, team) {
    return this.units.size === 0 && !this.orphaned
      ? game.teamUnits(team)
      : [...this.units].sort((a, b) => a - b);
  }

  drawBox(ctx, screen, camera, viewport) {
    const drag = this.drag;
    if (!drag || travel(drag.screen, screen) < DRAG_THRESHOLD) return;

    // anchored in the world, as the camera moves with the mouse
    const start = camera.worldToScreen(drag.world, viewport);
    const x = Math.min(start.x, screen.x);
    const y = Math.min(start.y, screen.y);
    const w = Math.abs(start.x - screen.x);
    const h = Math.abs(start.y - screen.y);

    ctx.fillStyle = 'rgba(0, 255, 0, 0.1)';
    ctx.fillRect(x, y, w, h);
    ctx.strokeStyle = 'rgba(0, 255, 0, 0.8)';
    ctx.lineWidth = 2;
    ctx.strokeRect(x, y, w, h);
  }
}
