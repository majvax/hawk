import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";

import {
  EVERYTHING,
  SECTIONS,
  SETS,
  type Section,
  accountSections,
  accountsIn,
  filesAccount,
  firstSet,
  implied,
  levelOf,
  may,
  mayRunScripts,
  mayUseFiles,
  mayWithPassword,
  nameProblem,
  sectionsFor,
  setsFor,
  summary,
  takesPassword,
  ticked,
  withoutAccount,
} from "./permissions.js";
import type { Account } from "./accounts.js";
import { Permissions } from "./security/fleet.js";

const idsOf = (sections: Section[]): string[] => sections.flatMap(({ ticks }) => ticks.map(({ id }) => id as string));
const everywhere = (): boolean => true;
const PLAIN = idsOf(SECTIONS);
const ACCOUNTS = idsOf(accountSections([], everywhere));
const ALL = [...PLAIN, ...ACCOUNTS];
const set = (name: string): string[] => SETS.find((set) => set.name === name)!.permissions;

test("they're the ones machines go by", () => {
  const source = readFileSync(new URL("../../client/src/may.rs", import.meta.url), "utf8");
  const names = [...source.matchAll(/^pub const \w+: &str = "([^"]+)";/gm)].map(([, name]) => name!);
  expect(names.length).toBeGreaterThan(30);
  expect(new Set(ALL.map((id) => id.split("@")[0]!))).toEqual(new Set(names));
  for (const { permissions } of SETS.filter(({ name }) => name !== "Everything")) {
    expect(permissions.filter((permission) => !ALL.includes(permission))).toEqual([]);
  }
  expect(ALL.filter((id) => !new Permissions(new Set(EVERYTHING)).has(id))).toEqual([]);
});

test("a tick brings what it needs, and takes along what needs it", () => {
  expect(ticked([], "screen.control", true)).toEqual(["screen.control", "screen.watch"]);
  expect(ticked([], "files.drop", true)).toEqual(["files.drop", "files.send@user"]);
  expect(ticked(["screen.watch", "screen.control", "power.lock"], "screen.watch", false)).toEqual(["power.lock"]);
  // One less than everything is all the others, each by itself.
  expect(new Set(ticked(EVERYTHING, "machine.rename", false))).toEqual(new Set(ALL.filter((id) => id !== "machine.rename" && !/@(user|password)$/.test(id))));
  expect(ticked(EVERYTHING, "machine.rename", true)).toEqual(EVERYTHING);
  // What there's no tick for stays.
  expect(ticked(["terminal.open@account:web"], "power.lock", true)).toContain("terminal.open@account:web");
});

test("accounts are ticked each by itself", () => {
  const web = "@account:web";
  const some = ticked(["terminal.open@user"], `files.get${web}`, true);
  expect(some).toEqual(["terminal.open@user", `files.get${web}`, `files.see${web}`]);
  expect(accountsIn(some)).toEqual(["web"]);
  expect(accountSections(accountsIn(some), everywhere).map(({ name }) => name)).toEqual([
    "As the signed-in user",
    "As web",
    "As any account, with its password",
    "As any account",
    "As System",
  ]);
  expect(withoutAccount(some, "web")).toEqual(["terminal.open@user"]);
  expect(ticked([], `health.end${web}`, true)).toEqual([`health.end${web}`, "health.processes"]);
  // In "any account" already, and gone with it, like what needed it.
  const any = ticked([], "files.see@any", true);
  expect([implied(any, `files.see${web}`), implied(any, "files.see@any"), implied(any, "files.see@system")]).toEqual([true, false, false]);
  const both = ticked(any, `files.get${web}`, true);
  expect(both).toEqual(["files.see@any", `files.get${web}`]);
  expect(ticked(both, "files.see@any", false)).toEqual([]);
  // Files are never System's.
  expect(ACCOUNTS.filter((id) => id.endsWith("@system"))).toEqual(["terminal.open@system", "scripts.run@system", "health.end@system"]);
});

test("a name is one that can be an account's", () => {
  expect(["kim", "CORP\\helper desk", "kim@corp.example"].map(nameProblem)).toEqual([null, null, null]);
  for (const name of ["root", "System", "NT AUTHORITY\\SYSTEM", "a,b", "a\nb", "x".repeat(201)]) expect(nameProblem(name)).not.toBeNull();
});

test("nothing that opens a terminal is ticked by itself", () => {
  expect(firstSet(everywhere)).toEqual(set("Can watch"));
  expect(firstSet((feature) => feature !== "screen")).toEqual(set("Health only"));
});

test("in a word or two", () => {
  for (const { name, permissions } of SETS) expect(summary(permissions)).toBe(name);
  const noScreen = (feature: string): boolean => feature !== "screen";
  // Without a screen there's nothing to view or control, nor to drop files on.
  const offered = setsFor(noScreen);
  expect(offered.map(({ name }) => name)).toEqual(["Terminal only", "Health only", "Full control", "Everything"]);
  for (const { name, permissions } of offered) expect(summary(permissions, noScreen)).toBe(name);
  const ticks = idsOf([...sectionsFor(noScreen), ...accountSections([], noScreen)]);
  expect(ticks).toContain("files.send@user");
  expect(ticks).not.toContain("files.drop");
  expect(summary(["screen.watch", "power.lock"])).toBe("Screen, Power");
  expect(summary(["*", "*@*"])).toBe("Owner");
  expect(summary([])).toBe("None");
  expect(summary(["terminal.open@account:web", "files.see@account:web"])).toBe("Files, Terminal and scripts (as web)");
  expect(summary(["terminal.open@user", "scripts.run@any", "terminal.open@system"])).toBe(
    "Terminal and scripts (also as any account, System)",
  );
  expect(summary(["terminal.open@password"])).toBe("Terminal and scripts (as any account with its password)");
});

test("the largest set there is in it, where there's little room", () => {
  const all = (...names: string[]) => names.flatMap((name) => set(name));
  for (const { name, permissions } of SETS) expect(levelOf(permissions)).toBe(name);
  expect(levelOf([...all("Can watch"), "power.lock"])).toBe("Can watch +");
  expect(levelOf([...new Set(all("Can control", "Health only"))])).toBe("Can control +");
  expect(levelOf([...all("Everything"), ...all("Can watch")])).toBe("Everything");
  expect(levelOf(["power.lock"])).toBe("Power");
  expect(levelOf(["*", "*@*"])).toBe("Owner");
  // What a machine doesn't have isn't said.
  const noScreen = (feature: string): boolean => feature !== "screen";
  expect(levelOf([...all("Can watch"), "power.lock"], noScreen)).toBe("Power");
  expect(levelOf(all("Can watch"), noScreen)).toBe("");
  expect(levelOf(all("Full control"), noScreen)).toBe("Full control");
});

test("what's chosen at first is something they may give", () => {
  expect(firstSet(everywhere, new Permissions(new Set(set("Health only"))))).toEqual(set("Health only"));
  expect(firstSet(everywhere, new Permissions(new Set(["power.lock"])))).toEqual([]);
});

test("an account that takes its password", () => {
  const given = { permissions: ["scripts.run@password", "scripts.run@account:web", "terminal.open@any"] };
  const takes = (name: "scripts.run" | "terminal.open", account: Account) => takesPassword(given, name, account);
  expect([takes("scripts.run", "account:kim"), takes("scripts.run", "account:web")]).toEqual([true, false]);
  expect([takes("scripts.run", "user"), takes("scripts.run", "system"), takes("terminal.open", "account:kim")]).toEqual([false, false, false]);
  expect([mayWithPassword(given, "scripts.run"), mayWithPassword(given, "terminal.open")]).toEqual([true, false]);
  // It's part of "any account", and there's no process ended that way.
  const any = ticked([], "terminal.open@any", true);
  expect(implied(any, "terminal.open@password")).toBe(true);
  expect(ACCOUNTS.filter((id) => id.endsWith("@password"))).toEqual(
    ["terminal.open", "scripts.run", "files.see", "files.get", "files.send"].map((name) => `${name}@password`),
  );
});

test("what a machine lets this account do", () => {
  const machine = { permissions: ["scripts.run@user", "health.numbers"] };
  expect([may(machine, "health.numbers"), may(machine, "health.history"), mayRunScripts(machine)]).toEqual([true, false, true]);
  expect(may({ permissions: ["*", "*@*"] }, "terminal.open@system")).toBe(true);
  const files = (...permissions: string[]) => [mayUseFiles({ permissions }), filesAccount({ permissions })];
  expect(files("files.see@account:web", "terminal.open@account:kim")).toEqual([true, "account:web"]);
  expect(files("files.see@any")).toEqual([true, "user"]);
  expect(files("terminal.open@user")).toEqual([false, "user"]);
});
