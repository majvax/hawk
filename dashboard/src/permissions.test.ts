import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";

import { EVERYTHING, SECTIONS, SETS, may, mayRunScripts, sectionsFor, setsFor, summary, ticked } from "./permissions.js";
import { Permissions } from "./security/fleet.js";

const ALL = SECTIONS.flatMap(({ ticks }) => ticks.map(({ id }) => id as string));
const set = (name: string): string[] => SETS.find((set) => set.name === name)!.permissions;

test("they're the ones machines go by", () => {
  const source = readFileSync(new URL("../../client/src/may.rs", import.meta.url), "utf8");
  const names = [...source.matchAll(/^pub const \w+: &str = "([^"]+)";/gm)].map(([, name]) => name!);
  expect(names.length).toBeGreaterThan(30);
  expect(new Set(ALL.map((id) => id.split("@")[0]!))).toEqual(new Set(names));
  for (const { permissions } of SETS.filter(({ name }) => name !== "Administrators")) {
    expect(permissions.filter((permission) => !ALL.includes(permission))).toEqual([]);
  }
  expect(ALL.filter((id) => !new Permissions(new Set(EVERYTHING)).has(id))).toEqual([]);
});

test("a tick brings what it needs, and takes along what needs it", () => {
  expect(ticked([], "screen.control", true)).toEqual(["screen.control", "screen.watch"]);
  expect(ticked([], "files.drop", true)).toEqual(["files.drop", "files.send"]);
  expect(ticked(["screen.watch", "screen.control", "power.lock"], "screen.watch", false)).toEqual(["power.lock"]);
  // One less than everything is all the others, each by itself.
  expect(new Set(ticked(EVERYTHING, "machine.rename", false))).toEqual(new Set(ALL.filter((id) => id !== "machine.rename")));
  expect(ticked(EVERYTHING, "machine.rename", true)).toEqual(EVERYTHING);
  // What there's no tick for stays.
  expect(ticked(["terminal.open@account:web"], "power.lock", true)).toContain("terminal.open@account:web");
});

test("in a word or two", () => {
  for (const { name, permissions } of SETS) expect(summary(permissions)).toBe(name);
  const noScreen = (feature: string): boolean => feature !== "screen";
  // Without a screen there's nothing to view or control, nor to drop files on.
  const offered = setsFor(noScreen);
  expect(offered.map(({ name }) => name)).toEqual(["Terminal only", "Health only", "Technician", "Administrators"]);
  for (const { name, permissions } of offered) expect(summary(permissions, noScreen)).toBe(name);
  const ticks = sectionsFor(noScreen).flatMap(({ ticks }) => ticks.map(({ id }) => id));
  expect(ticks).toContain("files.send");
  expect(ticks).not.toContain("files.drop");
  expect(summary(["screen.watch", "power.lock"])).toBe("Screen, Power");
  expect(summary(["*", "*@*"])).toBe("Owner");
  expect(summary([])).toBe("None");
});

test("what a machine lets this account do", () => {
  const machine = { permissions: ["scripts.run@user", "health.numbers"] };
  expect([may(machine, "health.numbers"), may(machine, "health.history"), mayRunScripts(machine)]).toEqual([true, false, true]);
  expect(may({ permissions: ["*", "*@*"] }, "terminal.open@system")).toBe(true);
});
