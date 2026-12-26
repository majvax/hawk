import { describe, expect, test } from "bun:test";

import { closest, coverRect, frameAt, loadOrder, worthKeeping } from "./frames.js";

describe("the film's frames", () => {
  test("load coarse to fine, each once", () => {
    const order = loadOrder(20);
    expect(order.slice(0, 3)).toEqual([0, 19, 16]);
    expect([...order].sort((a, b) => a - b)).toEqual(Array.from({ length: 20 }, (_, index) => index));
    expect(loadOrder(1)).toEqual([0]);
    expect(loadOrder(0)).toEqual([]);
  });

  test("follow the scroll from the first to the last", () => {
    expect(frameAt(0, 180)).toBe(0);
    expect(frameAt(0.5, 181)).toBe(90);
    expect(frameAt(1, 180)).toBe(179);
    expect(frameAt(-1, 180)).toBe(0);
    expect(frameAt(2, 180)).toBe(179);
  });

  test("aren't all decoded at once", () => {
    const kept = worthKeeping(90, 181);
    expect(kept.slice(0, 3)).toEqual([90, 91, 89]);
    expect(kept.length).toBeLessThan(30);
    expect(kept).toContain(0);
    expect(kept).toContain(180);
    expect(Math.min(...worthKeeping(2, 181))).toBe(0);
    expect(Math.max(...worthKeeping(180, 181))).toBe(180);
    expect(worthKeeping(0, 1)).toEqual([0]);
  });

  test("fall back to the closest one that's there", () => {
    const has = new Set([0, 16, 32]);
    expect(closest(16, 40, (index) => has.has(index))).toBe(16);
    expect(closest(23, 40, (index) => has.has(index))).toBe(16);
    expect(closest(25, 40, (index) => has.has(index))).toBe(32);
    expect(closest(5, 40, () => false)).toBe(null);
  });

  test("cover the screen without stretching", () => {
    expect(coverRect(1600, 900, 1600, 900)).toEqual({ x: 0, y: 0, width: 1600, height: 900 });
    const wide = coverRect(1600, 900, 2000, 900);
    expect(wide.width).toBe(2000);
    expect(wide.y).toBeLessThan(0);
    const tall = coverRect(1600, 900, 900, 900);
    expect(tall.height).toBe(900);
    expect(tall.x).toBe(-350);
  });
});
