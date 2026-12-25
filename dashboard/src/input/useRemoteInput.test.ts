import { afterEach, beforeEach, describe, expect, mock, test } from "bun:test";

import type { InputEvent } from "../protocol.js";

// The hook's keyboard handling, run without a DOM: React's hooks are
// stood in for (the effect runs at once, its cleanup on demand) and the
// canvas is a plain object that records its listeners.
let cleanups: Array<() => void> = [];
void mock.module("react", () => ({
  useState: <T>(initial: T) => [initial, () => {}],
  useRef: <T>(current: T) => ({ current }),
  useCallback: <T>(fn: T) => fn,
  useEffect: (effect: () => (() => void) | void) => {
    const cleanup = effect();
    if (typeof cleanup === "function") cleanups.push(cleanup);
  },
}));

const { isSasShortcut, useRemoteInput, wheelUnits } = await import("./useRemoteInput.js");

const keys = { ctrlKey: false, altKey: false, shiftKey: false, metaKey: false };

describe("isSasShortcut", () => {
  test("takes Ctrl+Alt+End", () => {
    expect(isSasShortcut({ ...keys, code: "End", ctrlKey: true, altKey: true })).toBe(true);
  });

  test("leaves End alone otherwise", () => {
    expect(isSasShortcut({ ...keys, code: "End" })).toBe(false);
    expect(isSasShortcut({ ...keys, code: "End", ctrlKey: true })).toBe(false);
    expect(isSasShortcut({ ...keys, code: "End", altKey: true })).toBe(false);
    expect(isSasShortcut({ ...keys, code: "End", ctrlKey: true, altKey: true, shiftKey: true })).toBe(false);
    expect(isSasShortcut({ ...keys, code: "Delete", ctrlKey: true, altKey: true })).toBe(false);
  });
});

describe("wheelUnits", () => {
  // Measured in Chromium 159 on Linux, one notch down each.
  test("a notch is 120 at any zoom", () => {
    expect(wheelUnits(120, 0, -120, 1)).toBe(120);
    expect(wheelUnits(80, 0, -80, 1.5)).toBe(120);
    expect(wheelUnits(179.11, 0, -179, 0.67)).toBe(120);
    expect(wheelUnits(-80, 0, 80, 1.5)).toBe(-120);
  });

  test("a notch is 120 whatever the lines per notch, or a side bar's width", () => {
    expect(wheelUnits(33.33, 0, -120, 1)).toBe(120);
    expect(wheelUnits(166.67, 0, -120, 1.26)).toBe(120);
    expect(wheelUnits(200, 0, -240, 1)).toBe(240);
  });

  test("lines, pages and browsers without wheelDelta", () => {
    expect(wheelUnits(3, 1, 0, 1)).toBe(120);
    expect(wheelUnits(-1, 2, 0, 1)).toBe(-120);
    expect(wheelUnits(100, 0, 0, 1)).toBe(120);
  });

  test("a touchpad's pixels aren't taken for notches", () => {
    expect(wheelUnits(40, 0, -120, 1)).toBe(48);
    expect(wheelUnits(5, 0, -15, 1)).toBe(6);
    expect(wheelUnits(10, 0, -10, 1)).toBe(10);
    expect(wheelUnits(0, 0, 0, 1)).toBe(0);
  });
});

type Listener = (event: unknown) => void;

class Target {
  listeners = new Map<string, Set<Listener>>();
  addEventListener(type: string, listener: Listener): void {
    let set = this.listeners.get(type);
    if (set === undefined) this.listeners.set(type, (set = new Set()));
    set.add(listener);
  }
  removeEventListener(type: string, listener: Listener): void {
    this.listeners.get(type)?.delete(listener);
  }
  fire(type: string, event: unknown = {}): void {
    for (const listener of this.listeners.get(type) ?? []) listener(event);
  }
}

const fakeDocument = Object.assign(new Target(), { activeElement: null as unknown });
const fakeWindow = Object.assign(new Target(), {
  setTimeout: globalThis.setTimeout.bind(globalThis),
  clearTimeout: globalThis.clearTimeout.bind(globalThis),
  requestAnimationFrame: () => 0,
  cancelAnimationFrame: () => {},
});

class Canvas extends Target {
  focus(): void {
    fakeDocument.activeElement = this;
    this.fire("focus");
  }
  blur(): void {
    fakeDocument.activeElement = null;
    this.fire("blur");
  }
}

// Modifiers as the browser reports them on each event, from what's held.
function keyEvent(code: string, held: Set<string>, repeat = false) {
  return {
    code,
    repeat,
    ctrlKey: held.has("ControlLeft"),
    altKey: held.has("AltLeft"),
    shiftKey: false,
    metaKey: false,
    preventDefault: () => {},
  };
}

interface Rig {
  canvas: Canvas;
  sent: InputEvent[];
  sas: { count: number };
  down: (code: string, repeat?: boolean) => void;
  up: (code: string) => void;
}

function rig(withSas: boolean): Rig {
  const canvas = new Canvas();
  const sent: InputEvent[] = [];
  const sas = { count: 0 };
  const held = new Set<string>();
  useRemoteInput(
    { current: canvas as unknown as HTMLCanvasElement },
    true,
    (event) => sent.push(event),
    null,
    withSas ? () => (sas.count += 1) : null,
  );
  canvas.focus();
  return {
    canvas,
    sent,
    sas,
    down: (code, repeat = false) => {
      held.add(code);
      canvas.fire("keydown", keyEvent(code, held, repeat));
    },
    up: (code) => {
      held.delete(code);
      canvas.fire("keyup", keyEvent(code, held));
    },
  };
}

const keyLog = (sent: InputEvent[]): string[] =>
  sent.flatMap((event) => (event.kind === "key" ? [`${event.code} ${event.down ? "down" : "up"}`] : []));

// Every key the machine was told is down was told it's up again.
function balanced(sent: InputEvent[]): boolean {
  const down = new Set<string>();
  for (const event of sent) {
    if (event.kind !== "key") continue;
    if (event.down) down.add(event.code);
    else down.delete(event.code);
  }
  return down.size === 0;
}

describe("Ctrl+Alt+End", () => {
  const saved = { window: globalThis.window, document: globalThis.document };
  beforeEach(() => {
    (globalThis as Record<string, unknown>).window = fakeWindow;
    (globalThis as Record<string, unknown>).document = fakeDocument;
  });
  afterEach(() => {
    for (const cleanup of cleanups) cleanup();
    cleanups = [];
    (globalThis as Record<string, unknown>).window = saved.window;
    (globalThis as Record<string, unknown>).document = saved.document;
  });

  test("presses Ctrl+Alt+Del once and never sends End", () => {
    const { down, up, sent, sas } = rig(true);
    down("ControlLeft");
    down("AltLeft");
    down("End");
    down("End", true);
    down("End", true);
    up("End");
    up("AltLeft");
    up("ControlLeft");
    expect(sas.count).toBe(1);
    expect(keyLog(sent)).toEqual(["ControlLeft down", "AltLeft down", "AltLeft up", "ControlLeft up"]);
  });

  test("leaves nothing held whatever order the keys come up in", () => {
    const { down, up, sent, sas } = rig(true);
    down("ControlLeft");
    down("AltLeft");
    down("End");
    up("ControlLeft");
    up("AltLeft");
    // End still down, now without the modifiers: its repeats are plain End.
    down("End", true);
    up("End");
    expect(sas.count).toBe(1);
    expect(balanced(sent)).toBe(true);
    expect(keyLog(sent).filter((key) => key.startsWith("End"))).toEqual(["End down", "End up"]);
  });

  test("an End already held when Ctrl+Alt join it still comes up", () => {
    const { down, up, sent, sas } = rig(true);
    down("End");
    down("ControlLeft");
    down("AltLeft");
    down("End", true); // a repeat with the modifiers: swallowed, no press
    up("End");
    up("AltLeft");
    up("ControlLeft");
    expect(sas.count).toBe(0);
    expect(balanced(sent)).toBe(true);
  });

  test("losing focus mid-shortcut lets go of Ctrl and Alt", () => {
    const { canvas, down, sent, sas } = rig(true);
    down("ControlLeft");
    down("AltLeft");
    down("End");
    canvas.blur();
    expect(sas.count).toBe(1);
    expect(balanced(sent)).toBe(true);
    expect(keyLog(sent).some((key) => key.startsWith("End"))).toBe(false);
  });

  test("without Ctrl+Alt+Del allowed, the keys go through as they are", () => {
    const { down, up, sent } = rig(false);
    down("ControlLeft");
    down("AltLeft");
    down("End");
    up("End");
    up("AltLeft");
    up("ControlLeft");
    expect(keyLog(sent)).toEqual([
      "ControlLeft down",
      "AltLeft down",
      "End down",
      "End up",
      "AltLeft up",
      "ControlLeft up",
    ]);
  });
});

describe("mouse and touch", () => {
  const saved = { window: globalThis.window, document: globalThis.document };
  beforeEach(() => {
    (globalThis as Record<string, unknown>).window = fakeWindow;
    (globalThis as Record<string, unknown>).document = fakeDocument;
  });
  afterEach(() => {
    for (const cleanup of cleanups) cleanup();
    cleanups = [];
    (globalThis as Record<string, unknown>).window = saved.window;
    (globalThis as Record<string, unknown>).document = saved.document;
  });

  // Somebody may be using the machine's own pointer.
  test("passing over, dragging across or scrolling on the screen sends nothing until it's clicked", () => {
    const { canvas, sent } = rig(false);
    Object.assign(canvas, {
      getBoundingClientRect: () => ({ left: 0, top: 0, width: 100, height: 100 }),
      setPointerCapture: () => {},
      hasPointerCapture: () => false,
    });
    let scrolled = true;
    const event = (buttons: number) => ({
      pointerType: "mouse",
      pointerId: 1,
      clientX: 50,
      clientY: 25,
      buttons,
      deltaX: 0,
      deltaY: 100,
      deltaMode: 0,
      preventDefault: () => (scrolled = false),
    });
    canvas.blur();
    canvas.fire("pointermove", event(0));
    canvas.fire("pointermove", event(1)); // a drag that began elsewhere
    canvas.fire("pointerup", event(0));
    canvas.fire("wheel", event(0));
    expect(sent).toEqual([]);
    expect(scrolled).toBe(true);

    canvas.fire("pointerdown", event(1));
    canvas.fire("pointerup", event(0));
    canvas.fire("wheel", event(0));
    expect(sent.map(({ kind }) => kind)).toEqual(["mouse_move", "mouse_button", "mouse_move", "mouse_button", "wheel"]);
    expect(scrolled).toBe(false);

    // Another window took the focus; the page's focused element is the same.
    canvas.fire("blur");
    canvas.fire("wheel", event(0));
    expect(sent).toHaveLength(5);
  });

  test("the wheel turns where the pointer is, not where it last was sent", () => {
    const { canvas, sent } = rig(false);
    Object.assign(canvas, { getBoundingClientRect: () => ({ left: 0, top: 0, width: 100, height: 100 }) });
    canvas.focus();
    const event = { pointerType: "mouse", clientX: 50, clientY: 25, buttons: 0, preventDefault: () => {} };
    canvas.fire("pointermove", event);
    canvas.fire("wheel", { ...event, deltaX: 0, deltaY: 100, deltaMode: 0, wheelDeltaX: 0, wheelDeltaY: -120 });
    expect(sent).toEqual([
      { kind: "mouse_move", x: 0.5, y: 0.25 },
      { kind: "wheel", dx: 0, dy: -120 },
    ]);
  });

  // Fingers are useTouchInput's; the mouse still goes through here.
  test("leaves touches alone and still takes the mouse", () => {
    const { canvas, sent } = rig(false);
    Object.assign(canvas, {
      getBoundingClientRect: () => ({ left: 0, top: 0, width: 100, height: 100 }),
      setPointerCapture: () => {},
      hasPointerCapture: () => false,
    });
    const pointer = (pointerType: string, buttons: number) => ({
      pointerType,
      pointerId: 1,
      clientX: 50,
      clientY: 25,
      buttons,
      preventDefault: () => {},
    });
    canvas.fire("pointerdown", pointer("touch", 1));
    canvas.fire("pointermove", pointer("touch", 1));
    canvas.fire("pointerup", pointer("touch", 0));
    canvas.fire("pointercancel", pointer("touch", 0));
    expect(sent).toEqual([]);
    canvas.fire("pointerdown", pointer("mouse", 1));
    canvas.fire("pointerup", pointer("mouse", 0));
    expect(sent).toEqual([
      { kind: "mouse_move", x: 0.5, y: 0.25 },
      { kind: "mouse_button", button: "left", down: true },
      { kind: "mouse_move", x: 0.5, y: 0.25 },
      { kind: "mouse_button", button: "left", down: false },
    ]);
  });
});
