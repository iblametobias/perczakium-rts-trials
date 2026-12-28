/** Screen pixels per second, whatever the zoom */
export const PAN_SPEED = 900;
/** A hitch moves the camera no further than a frame of this length */
export const MAX_PAN_DT = 0.05;
/** Width in pixels of the edge zone that pans */
const EDGE_MARGIN = 8;
export const MAX_ZOOM = 12;
const WHEEL_STEP = 1.2;

const clamp = (v, lo, hi) => Math.min(Math.max(v, lo), hi);

export class Camera {
  constructor(position) {
    this.position = { ...position };
    this.zoom = 1;
  }

  worldToScreen(p, screen) {
    return {
      x: (p.x - this.position.x) * this.zoom + screen.x * 0.5,
      y: (p.y - this.position.y) * this.zoom + screen.y * 0.5,
    };
  }

  screenToWorld(p, screen) {
    return {
      x: (p.x - screen.x * 0.5) / this.zoom + this.position.x,
      y: (p.y - screen.y * 0.5) / this.zoom + this.position.y,
    };
  }

  /** Scales the zoom, keeping the world point under `anchor` where it is */
  zoomAt(anchor, factor, screen, map) {
    const world = this.screenToWorld(anchor, screen);
    const [min, max] = zoomLimits(screen, map);
    this.zoom = clamp(this.zoom * factor, min, max);
    this.position = {
      x: world.x - (anchor.x - screen.x * 0.5) / this.zoom,
      y: world.y - (anchor.y - screen.y * 0.5) / this.zoom,
    };
  }

  pan(direction, dt) {
    const step = (PAN_SPEED * Math.min(dt, MAX_PAN_DT)) / this.zoom;
    this.position = {
      x: this.position.x + direction.x * step,
      y: this.position.y + direction.y * step,
    };
  }

  /** Keeps the view centre on the map and the zoom in range */
  clamp(screen, map) {
    const [min, max] = zoomLimits(screen, map);
    this.zoom = clamp(this.zoom, min, max);
    this.position = { x: clamp(this.position.x, 0, map.x), y: clamp(this.position.y, 0, map.y) };
  }
}

/** The furthest out still shows the whole map */
export function zoomLimits(screen, map) {
  // a minimised window reports a zero size
  const fit = Math.max(Math.min(screen.x / map.x, screen.y / map.y), 0.01);
  return [fit, Math.max(MAX_ZOOM, fit)];
}

/**
 * Unit vector, or zero, from the held directions and the pointer on the screen
 * edge. `pointer` is `null` when it must not pan
 */
export function panDirection(left, right, up, down, pointer, screen) {
  const p =
    pointer && pointer.x >= 0 && pointer.y >= 0 && pointer.x <= screen.x && pointer.y <= screen.y
      ? pointer
      : null;
  left ||= p !== null && p.x < EDGE_MARGIN;
  right ||= p !== null && p.x >= screen.x - EDGE_MARGIN;
  up ||= p !== null && p.y < EDGE_MARGIN;
  down ||= p !== null && p.y >= screen.y - EDGE_MARGIN;

  const x = Number(right) - Number(left);
  const y = Number(down) - Number(up);
  const length = Math.hypot(x, y);
  return length === 0 ? { x: 0, y: 0 } : { x: x / length, y: y / length };
}

/** Keyboard, edge and wheel control of a `Camera` */
export class CameraControls {
  /** `busy` is set while the pointer is used for a selection box or the minimap */
  update(camera, map, fullscreen, busy, input, screen, frameTime) {
    const held = (a, b) => input.isKeyDown(a) || input.isKeyDown(b);
    const direction = panDirection(
      held('KeyA', 'ArrowLeft'),
      held('KeyD', 'ArrowRight'),
      held('KeyW', 'ArrowUp'),
      held('KeyS', 'ArrowDown'),
      fullscreen && !busy && input.mouseInside ? input.mouse : null,
      screen,
    );
    camera.pan(direction, frameTime);

    if (input.wheel !== 0) camera.zoomAt(input.mouse, WHEEL_STEP ** input.wheel, screen, map);
    camera.clamp(screen, map);
  }
}
