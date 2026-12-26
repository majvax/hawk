import { describe, expect, test } from "bun:test";

import type { Machine } from "../protocol.js";
import type { FleetState } from "./fleet.js";
import { areaPath, fleetTotals, roundBytes, slices } from "./fleetNumbers.js";
import { EMPTY_METRICS, type Sample } from "./metrics.js";

const GB = 1024 ** 3;

describe("slices", () => {
  const over = { start: 0, end: 10, count: 5, step: 1 };

  test("each is the mean of what fell in it", () => {
    expect(slices([0, 1, 2, 3, 4, 5, 6, 7, 8, 9], [0, 2, 4, 6, 8, 10, 12, 14, 16, 18], over)).toEqual([1, 5, 9, 13, 17]);
  });

  test("a machine that was off leaves a gap", () => {
    const cut = slices([0, 9], [5, 7], { ...over, count: 10 });
    expect(cut[0]).toBe(5);
    expect(cut[9]).toBe(7);
    expect(cut.slice(1, 9).every(Number.isNaN)).toBe(true);
  });

  test("points further apart than a slice are joined", () => {
    expect(slices([0, 4, 8], [0, 4, 8], { start: 0, end: 10, count: 10, step: 4 }).slice(0, 9)).toEqual([0, 1, 2, 3, 4, 5, 6, 7, 8]);
  });

  test("ignores what's outside, and what isn't a number", () => {
    expect(slices([-5, 1, 20], [9, Number.NaN, 9], over).every(Number.isNaN)).toBe(true);
  });
});

describe("areaPath", () => {
  test("goes from the bottom to the top, and no further", () => {
    expect(areaPath([0, 100, 250], 20, 10, 100).line).toBe("M0.0,10.0L10.0,0.0L20.0,0.0");
  });

  test("breaks where there's nothing, and shows a slice alone", () => {
    const { line, area } = areaPath([50, Number.NaN, 50, 50], 30, 10, 100);
    expect(line).toBe("M0.0,5.0L1.0,5.0M20.0,5.0L30.0,5.0");
    expect(area.match(/Z/g)?.length).toBe(2);
    expect(areaPath([Number.NaN], 30, 10, 100)).toEqual({ line: "", area: "" });
  });
});

test("an axis in bytes ends on a round number", () => {
  expect(roundBytes(0)).toBe(1);
  expect(roundBytes(3.2 * 1024 ** 2)).toBe(5 * 1024 ** 2);
  expect(roundBytes(1010)).toBe(1024);
});

describe("fleetTotals", () => {
  const machine = (id: string, online = true): Machine => ({ id, name: id, online }) as Machine;
  const entry = (sample: Partial<Sample>) => ({
    ...EMPTY_METRICS,
    refused: null,
    latest: { cpu: 0, mem_used: 0, mem_total: 0, net_rx: 0, net_tx: 0, volumes: [], ...sample } as unknown as Sample,
  });

  test("adds up the machines that say something, and no others", () => {
    const fleet: FleetState = {
      a: entry({ cpu: 10, mem_used: 4 * GB, mem_total: 16 * GB, net_rx: 5, volumes: [{ name: "C:", label: "", total: 100, free: 50 }] }),
      b: entry({ cpu: 50, mem_used: 8 * GB, mem_total: 16 * GB, net_tx: 7, volumes: [{ name: "/", label: "", total: 100, free: 5 }] }),
      // Its last words, from before it was shut down.
      gone: entry({ cpu: 100, mem_used: GB, mem_total: GB }),
    };
    const totals = fleetTotals([machine("a"), machine("b"), machine("gone", false), machine("quiet")], fleet);
    expect(totals).toMatchObject({ machines: 4, online: 3, reporting: 2, cpu: 30, rx: 5, tx: 7, storageUsed: 145, storageTotal: 200 });
    expect(totals.memoryUsed).toBe(12 * GB);
    expect(totals.busiest?.machine.id).toBe("b");
    expect(totals.volumes.map((volume) => volume.name)).toEqual(["/", "C:"]);
  });

  test("has no mean of nothing", () => {
    expect(fleetTotals([machine("a")], {}).cpu).toBeNull();
  });
});
