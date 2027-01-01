import { expect, test } from "bun:test";

import { lost, whileRemoving } from "./lostMachines.js";
import type { Machine } from "./protocol.js";

const machine = (id: string): Machine => ({ id, name: id }) as Machine;
const [a, b] = [machine("a"), machine("b")];

test("a machine in use that's gone is said", () => {
  expect(lost([a], [a, b])).toBeNull();
  expect(lost([a], [b])).toBe(a);
  expect(lost([a, b], [b])).toBe(a);
  expect(lost([], [])).toBeNull();
});

test("not to whoever removed it, unless that failed", async () => {
  await expect(whileRemoving("a", () => Promise.reject(new Error("no")))).rejects.toThrow("no");
  expect(lost([a], [])).toBe(a);
  let during: Machine | null = a;
  await whileRemoving("a", async () => {
    during = lost([a], []);
  });
  expect(during).toBeNull();
  expect(lost([a], [])).toBeNull();
  expect(lost([a, b], [])).toBe(b);
});
