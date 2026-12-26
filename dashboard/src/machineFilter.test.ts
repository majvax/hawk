import { expect, test } from "bun:test";

import { NO_FILTER, filterMachines, tagCounts, toggleTag } from "./machineFilter.js";
import type { Machine } from "./protocol.js";

const machine = (name: string, tags?: string[]): Machine =>
  ({ id: name, name, hostname: `${name}-host`, ownerEmail: "you@example.com", tags }) as Machine;

const machines = [machine("Reception", ["Office", "Windows"]), machine("Server", ["office"]), machine("Old laptop")];
const found = (text: string, tags: string[] = []): string[] =>
  filterMachines(machines, { text, tags }).map(({ name }) => name);

test("words find machines by name, host, owner or tag", () => {
  expect(filterMachines(machines, NO_FILTER)).toBe(machines);
  expect(found("  LAP ")).toEqual(["Old laptop"]);
  expect(found("office")).toEqual(["Reception", "Server"]);
  expect(found("windows recep")).toEqual(["Reception"]);
  expect(found("windows laptop")).toEqual([]);
  expect(found("you@")).toHaveLength(3);
});

test("a machine has all the chosen tags", () => {
  expect(found("", ["OFFICE"])).toEqual(["Reception", "Server"]);
  expect(found("", ["office", "windows"])).toEqual(["Reception"]);
  expect(found("server", ["windows"])).toEqual([]);
});

test("tags are counted and toggled whatever their case", () => {
  expect(tagCounts(machines)).toEqual([
    { tag: "Office", count: 2 },
    { tag: "Windows", count: 1 },
  ]);
  expect(toggleTag(["Office"], "Home")).toEqual(["Office", "Home"]);
  expect(toggleTag(["Office", "Home"], "office")).toEqual(["Home"]);
});
