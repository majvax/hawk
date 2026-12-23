import { describe, expect, test } from "bun:test";

import type { Terminal } from "@xterm/xterm";

import { isShiftEnter, sendShiftEnter, SHIFT_ENTER } from "./shiftEnter.js";

const enter = { key: "Enter", shiftKey: true, ctrlKey: false, altKey: false, metaKey: false, isComposing: false };

// What sendShiftEnter uses of a terminal.
function fake() {
  const sent: string[] = [];
  const modes = new Map<string, (params: (number | number[])[]) => boolean>();
  let onKey: (event: KeyboardEvent) => boolean = () => true;
  const terminal = {
    parser: {
      registerCsiHandler: ({ final }: { final: string }, handler: (params: (number | number[])[]) => boolean) =>
        modes.set(final, handler),
    },
    attachCustomKeyEventHandler: (handler: typeof onKey) => (onKey = handler),
    input: (text: string) => sent.push(text),
  };
  sendShiftEnter(terminal as unknown as Terminal);
  let prevented = 0;
  const press = (type: string, more = {}): boolean =>
    onKey({ ...enter, ...more, type, preventDefault: () => prevented++ } as unknown as KeyboardEvent);
  return { sent, press, mode: (final: "h" | "l", ...params: number[]) => modes.get(final)?.(params), prevented: () => prevented };
}

describe("Shift+Enter", () => {
  test("only that key", () => {
    expect(isShiftEnter(enter)).toBe(true);
    for (const other of [{ shiftKey: false }, { ctrlKey: true }, { altKey: true }, { metaKey: true }, { isComposing: true }, { key: "a" }]) {
      expect(isShiftEnter({ ...enter, ...other })).toBe(false);
    }
  });

  test("is sent once, as the full key", () => {
    const { sent, press, mode, prevented } = fake();
    expect(mode("h", 25, 9001)).toBe(false);
    expect([press("keydown"), press("keypress"), press("keyup")]).toEqual([false, false, false]);
    expect(sent).toEqual([SHIFT_ENTER]);
    expect(prevented()).toBe(1);
    expect(press("keydown", { shiftKey: false })).toBe(true);
    expect(sent).toHaveLength(1);
  });

  test("stays Enter for a console that doesn't understand it", () => {
    const { sent, press, mode } = fake();
    expect(press("keydown")).toBe(true);
    mode("h", 9001);
    mode("l", 9001);
    expect(press("keydown")).toBe(true);
    expect(sent).toEqual([]);
  });
});
