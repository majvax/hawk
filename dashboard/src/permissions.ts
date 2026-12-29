// What there is to allow on a machine, as people are shown it, and the
// ready-made sets. The names are client/src/may.rs's, which the machines go
// by; client/tests/vectors.json holds both to the same.
import type { Feature, Machine, PowerAction } from "./protocol.js";
import { Permissions } from "./security/fleet.js";

export type Permission =
  | "screen.watch"
  | "screen.sound"
  | "screen.control"
  | "screen.sas"
  | "clipboard.read"
  | "clipboard.paste"
  | "files.see"
  | "files.get"
  | "files.send"
  | "files.drop"
  | "terminal.keep"
  | "scripts.wait"
  | "scripts.schedule"
  | "health.numbers"
  | "health.history"
  | "health.processes"
  | "health.hardware"
  | "health.programs"
  | "alerts.see"
  | "power.lock"
  | "power.sign-out"
  | "power.restart"
  | "power.sleep"
  | "power.shut-down"
  | "config.see"
  | "config.change"
  | "alerts.change"
  | "machine.update"
  | "machine.rename"
  | AsAccount;

// Done as one of the computer's accounts, which is part of the permission.
export type AccountPermission = "terminal.open" | "scripts.run" | "health.end";
type AsAccount = `${AccountPermission}@${"user" | "system"}`;

export interface Tick {
  id: Permission;
  label: string;
  hint?: string;
  // What it's no use without.
  needs?: Permission;
  // The part of a machine it's about, if that's another than its section's.
  feature?: Feature;
}

export interface Section {
  name: string;
  // The part of a machine it's about, for those without it.
  feature?: Feature;
  ticks: Tick[];
}

export const SECTIONS: Section[] = [
  {
    name: "Screen",
    feature: "screen",
    ticks: [
      { id: "screen.watch", label: "Watch the screen" },
      { id: "screen.sound", label: "Sound", hint: "Hear it, and choose the output", needs: "screen.watch" },
      {
        id: "screen.control",
        label: "Mouse and keyboard",
        hint: "In practice nearly all the signed-in user can do, files and a terminal included",
        needs: "screen.watch",
      },
      { id: "screen.sas", label: "Ctrl+Alt+Del", hint: "On Windows", needs: "screen.watch" },
      { id: "clipboard.read", label: "Read the clipboard", hint: "Text and pictures", needs: "screen.watch" },
      { id: "clipboard.paste", label: "Paste into it", hint: "Text and pictures", needs: "screen.watch" },
    ],
  },
  {
    name: "Files",
    feature: "files",
    ticks: [
      { id: "files.see", label: "See the drop folder" },
      { id: "files.get", label: "Get files", hint: "Out of the drop folder", needs: "files.see" },
      { id: "files.send", label: "Send files", hint: "Into the drop folder" },
      {
        id: "files.drop",
        label: "Drop files on the screen",
        hint: "Where the pointer is: the desktop, an open folder, a program",
        needs: "files.send",
        feature: "screen",
      },
    ],
  },
  {
    name: "Terminal and scripts",
    feature: "shell",
    ticks: [
      { id: "terminal.open@user", label: "Terminal", hint: "As the signed-in user, with all their files" },
      {
        id: "terminal.open@system",
        label: "Terminal as System",
        hint: "Root on Linux. It can't be fully taken back: they could leave themselves another way in",
      },
      { id: "terminal.keep", label: "Leave terminals running", hint: "And come back to them" },
      { id: "scripts.run@user", label: "Run scripts", hint: "As the signed-in user: the same as a terminal" },
      {
        id: "scripts.run@system",
        label: "Run scripts as System",
        hint: "Root on Linux. It can't be fully taken back either",
      },
      { id: "scripts.wait", label: "Scripts for when it's off", hint: "They wait, and run later" },
      { id: "scripts.schedule", label: "Schedules", hint: "Have scripts run again and again" },
    ],
  },
  {
    name: "Health",
    feature: "metrics",
    ticks: [
      { id: "health.numbers", label: "Numbers", hint: "Processor, memory, disks and network, live" },
      { id: "health.history", label: "History", hint: "The same over time", needs: "health.numbers" },
      { id: "health.processes", label: "Processes", hint: "See what's running" },
      {
        id: "health.end@user",
        label: "End processes",
        hint: "Those of the signed-in user",
        needs: "health.processes",
      },
      {
        id: "health.end@system",
        label: "End any process",
        hint: "Other accounts' and the computer's own too",
        needs: "health.processes",
      },
      { id: "health.hardware", label: "Hardware", hint: "The model, disks and graphics card" },
      { id: "health.programs", label: "Installed programs" },
      { id: "alerts.see", label: "See alerts", hint: "What's watched, and what happened" },
    ],
  },
  {
    name: "Power",
    ticks: [
      { id: "power.lock", label: "Lock" },
      { id: "power.sign-out", label: "Sign out", hint: "Closes what's open" },
      { id: "power.restart", label: "Restart" },
      { id: "power.sleep", label: "Sleep and hibernate", hint: "It may not come back by itself" },
      { id: "power.shut-down", label: "Shut down", hint: "It may not come back by itself" },
    ],
  },
  {
    name: "The machine",
    ticks: [
      { id: "config.see", label: "See its config" },
      { id: "config.change", label: "Change its config", needs: "config.see" },
      { id: "alerts.change", label: "Change alerts", hint: "What's watched, and who is told", needs: "alerts.see" },
      { id: "machine.update", label: "Update the agent" },
      { id: "machine.rename", label: "Rename" },
    ],
  },
];

const TICKS = SECTIONS.flatMap(({ ticks }) => ticks);

const VIEW = ["screen.watch", "screen.sound", "clipboard.read"];
const FILES = ["files.see", "files.get", "files.send"];
const ALL_POWER = ["power.lock", "power.sign-out", "power.restart", "power.sleep", "power.shut-down"];
const TERMINAL = ["terminal.open@user", "terminal.keep", "scripts.run@user", "scripts.wait"];
const HEALTH = [
  "health.numbers",
  "health.history",
  "health.processes",
  "health.hardware",
  "health.programs",
  "alerts.see",
];
const CONTROL = [...VIEW, "screen.control", "screen.sas", "clipboard.paste", ...FILES, "files.drop", ...ALL_POWER, "config.see"];

// What a later Hawk adds is in this too.
export const EVERYTHING = ["*", "*@any", "*@system"];

interface Preset {
  name: string;
  // What it's nothing without.
  feature?: Feature;
  permissions: string[];
}

export const SETS: Preset[] = [
  { name: "View only", feature: "screen", permissions: VIEW },
  { name: "Can control", feature: "screen", permissions: CONTROL },
  { name: "Terminal only", permissions: [...TERMINAL, ...FILES] },
  { name: "Health only", permissions: HEALTH },
  {
    name: "Technician",
    permissions: [
      ...CONTROL,
      ...TERMINAL,
      "scripts.schedule",
      ...HEALTH,
      "health.end@user",
      "alerts.change",
      "machine.update",
      "machine.rename",
    ],
  },
  { name: "Administrators", permissions: EVERYTHING },
];

type Fits = (feature: Feature) => boolean;

// What there is to tick on a machine, by what it has.
export function sectionsFor(fits: Fits): Section[] {
  return SECTIONS.filter(({ feature }) => feature === undefined || fits(feature)).map((section) => ({
    ...section,
    ticks: section.ticks.filter(({ feature }) => feature === undefined || fits(feature)),
  }));
}

// The sets there are for it, without what it doesn't have.
export function setsFor(fits: Fits): Preset[] {
  const there = new Set<string>(sectionsFor(fits).flatMap(({ ticks }) => ticks.map(({ id }) => id)));
  return SETS.filter(({ feature }) => feature === undefined || fits(feature))
    .map((set) => ({ ...set, permissions: set.permissions.filter((id) => id.startsWith("*") || there.has(id)) }))
    .filter(({ permissions }) => permissions.length > 0);
}

const same = (one: readonly string[], other: readonly string[]): boolean =>
  one.length === other.length && one.every((permission) => other.includes(permission));

// Every one there is, each by itself.
function each(permissions: readonly string[]): Set<string> {
  const has = new Permissions(new Set(permissions));
  const other = permissions.filter((permission) => !permission.startsWith("*"));
  return new Set([...TICKS.map(({ id }) => id).filter((id) => has.has(id)), ...other]);
}

// With a tick changed, and what goes with it: "Mouse and keyboard" ticks
// "Watch the screen", and goes when that does.
export function ticked(permissions: readonly string[], id: Permission, on: boolean): string[] {
  const all = each(permissions);
  if (on === all.has(id)) return [...permissions];
  if (on) {
    for (let next: Permission | undefined = id; next !== undefined; ) {
      all.add(next);
      next = TICKS.find((tick) => tick.id === next)?.needs;
    }
  } else {
    const gone: string[] = [id];
    for (const next of gone) {
      all.delete(next);
      gone.push(...TICKS.filter(({ needs }) => needs === next).map((tick) => tick.id));
    }
  }
  return [...all];
}

// In a word or two: the set it is, or the parts there's something of.
export function summary(permissions: readonly string[], fits: Fits = () => true): string {
  const set = [...SETS, ...setsFor(fits)].find((set) => same(permissions, set.permissions));
  if (set !== undefined) return set.name;
  const has = new Permissions(new Set(permissions));
  if (has.has("*@*")) return "Owner";
  const parts = SECTIONS.filter(({ ticks }) => ticks.some(({ id }) => has.has(id))).map(({ name }) => name);
  if (parts.length === 0) return "None";
  return parts.length === SECTIONS.length ? "A bit of everything" : parts.join(", ");
}

export const POWER: Record<PowerAction, Permission> = {
  lock: "power.lock",
  sign_out: "power.sign-out",
  sleep: "power.sleep",
  hibernate: "power.sleep",
  restart: "power.restart",
  shut_down: "power.shut-down",
};

const read = new WeakMap<readonly string[], Permissions>();

export function permissionsOf({ permissions }: Pick<Machine, "permissions">): Permissions {
  const known = read.get(permissions) ?? new Permissions(new Set(permissions));
  read.set(permissions, known);
  return known;
}

export const may = (machine: Pick<Machine, "permissions">, permission: Permission): boolean =>
  permissionsOf(machine).has(permission);

export const mayOpenTerminals = (machine: Pick<Machine, "permissions">): boolean =>
  permissionsOf(machine).hasAsAny("terminal.open");
export const mayRunScripts = (machine: Pick<Machine, "permissions">): boolean =>
  permissionsOf(machine).hasAsAny("scripts.run");
export const mayUseFiles = (machine: Pick<Machine, "permissions">): boolean =>
  (["files.see", "files.get", "files.send", "files.drop"] as const).some((name) => may(machine, name));
