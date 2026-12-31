import { expect, test } from "bun:test";

import { NO_FILTER, filterMachines, isFiltering, tagCounts, toggleTag } from "./machineFilter.js";
import type { Machine } from "./protocol.js";

const machine = (name: string, tags?: string[]): Machine =>
  ({ id: name, name, hostname: `${name}-host`, ownerEmail: "you@example.com", tags }) as Machine;

const machines = [machine("Reception", ["Office", "Windows"]), machine("Server", ["office"]), machine("Old laptop")];
const found = (text: string, tags: string[] = []): string[] =>
  filterMachines(machines, { text, tags, only: null }).map(({ name }) => name);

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

test("only those that are offline, or that need someone", () => {
  const some = [
    { ...machine("On"), online: true, fleet: "f" },
    { ...machine("Off"), online: false, fleet: "f" },
    { ...machine("New"), online: true, fleet: null },
    { ...machine("Changed"), online: true, fleet: "f", waiting: [{}] },
  ] as Machine[];
  const only = (which: "attention" | "offline"): string[] =>
    filterMachines(some, { ...NO_FILTER, only: which }, (id) => id === "On").map(({ name }) => name);
  expect(only("offline")).toEqual(["Off"]);
  expect(only("attention")).toEqual(["On", "New", "Changed"]);
  expect(isFiltering({ ...NO_FILTER, only: "offline" })).toBe(true);
});
