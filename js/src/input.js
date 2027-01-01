// Keyboard and mouse state between two frames.

// keys the game uses, whose browser default would get in the way
const OWN_KEYS = /^(Arrow|Key[ABDEFGSVW]$|Digit[0-4]$|F1$|F11$)/;

export class Input {
  down = new Set();
  pressed = new Set();
  buttons = new Set();
  buttonsPressed = new Set();
  buttonsReleased = new Set();
  mouse = { x: 0, y: 0 };
  /** False until the pointer has moved over the page, and after it leaves */
  mouseInside = false;
  wheel = 0;

  constructor(canvas) {
    const move = (e) => {
      const rect = canvas.getBoundingClientRect();
      this.mouse = { x: e.clientX - rect.left, y: e.clientY - rect.top };
      this.mouseInside = true;
    };
    window.addEventListener('keydown', (e) => {
      // leave the browser's own shortcuts alone, except while Ctrl gives an order
      if (OWN_KEYS.test(e.code) && !e.metaKey) e.preventDefault();
      if (!e.repeat) this.pressed.add(e.code);
      this.down.add(e.code);
    });
    window.addEventListener('keyup', (e) => this.down.delete(e.code));
    window.addEventListener('blur', () => {
      this.down.clear();
      for (const b of this.buttons) this.buttonsReleased.add(b);
      this.buttons.clear();
    });
    canvas.addEventListener('mousemove', move);
    canvas.addEventListener('mousedown', (e) => {
      e.preventDefault();
      move(e);
      this.buttons.add(e.button);
      this.buttonsPressed.add(e.button);
    });
    window.addEventListener('mouseup', (e) => {
      move(e);
      if (this.buttons.delete(e.button)) this.buttonsReleased.add(e.button);
    });
    document.documentElement.addEventListener('mouseleave', () => (this.mouseInside = false));
    canvas.addEventListener('contextmenu', (e) => e.preventDefault());
    canvas.addEventListener(
      'wheel',
      (e) => {
        e.preventDefault();
        move(e);
        // up is positive; one notch is one step, touchpads send fractions
        const lines = e.deltaMode === 0 ? e.deltaY / 100 : e.deltaY / 3;
        this.wheel -= Math.min(Math.max(lines, -1), 1);
      },
      { passive: false },
    );
  }

  isKeyDown(code) {
    return this.down.has(code);
  }
  isKeyPressed(code) {
    return this.pressed.has(code);
  }
  isMouseDown(button) {
    return this.buttons.has(button);
  }
  isMousePressed(button) {
    return this.buttonsPressed.has(button);
  }
  isMouseReleased(button) {
    return this.buttonsReleased.has(button);
  }
  endFrame() {
    this.pressed.clear();
    this.buttonsPressed.clear();
    this.buttonsReleased.clear();
    this.wheel = 0;
  }
}
