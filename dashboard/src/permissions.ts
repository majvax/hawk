// What there is to allow on a machine, as people are shown it, and the
// ready-made sets. The names are client/src/may.rs's, which the machines go
// by; client/tests/vectors.json holds both to the same.
import { type Account, nameOf, named } from "./accounts.js";
import type { Feature, Machine, PowerAction } from "./protocol.js";
import { Permissions } from "./security/fleet.js";

export type Permission =
  | "screen.watch"
  | "screen.sound"
  | "screen.control"
  | "screen.sas"
  | "clipboard.read"
  | "clipboard.paste"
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
  | "config.loosen"
  | "alerts.change"
  | "machine.update"
  | "machine.rename"
  | "viewers.see"
  | "activity.see"
  | "access.see"
  | "access.share"
  | "access.people"
  | "access.groups"
  | "access.own"
  | "machines.add"
  | "machines.move"
  | "machines.remove"
  | "fleets.create"
  | "fleets.remove"
  | AsAccount;

// Done as one of the computer's accounts, which is part of the permission. As
// "any", it's as any person's, without its password; as "password", as those
// they give the password of (signIn.ts).
export type AccountPermission =
  | "terminal.open"
  | "scripts.run"
  | "files.see"
  | "files.get"
  | "files.send"
  | "health.end";
export type Whose = Account | "any" | "password";
type AsAccount = `${AccountPermission}@${Whose}`;

export interface Tick {
  id: Permission;
  label: string;
  hint?: string;
  // What it's no use without.
  needs?: Permission;
  // The part of a machine it's about, if that's another than its section's.
  feature?: Feature;
  // Of no use on one machine alone.
  wide?: boolean;
}

export interface Section {
  name: string;
  // The part of a machine it's about, for those without it.
  feature?: Feature;
  ticks: Tick[];
}

// One of a computer's accounts, or a kind of them, and what may be done as it.
export interface AccountSection extends Section {
  whose: Whose;
  hint: string;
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
      {
        id: "files.drop",
        label: "Drop files on the screen",
        hint: "Where the pointer is: the desktop, an open folder, a program",
        needs: "files.send@user",
        feature: "files",
      },
    ],
  },
  {
    name: "Terminal and scripts",
    feature: "shell",
    ticks: [
      { id: "terminal.keep", label: "Leave terminals running", hint: "And come back to them" },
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
      {
        id: "config.loosen",
        label: "Loosen settings",
        hint: "Turn on terminals, files and what else lets people do more, where the machine allows it",
        needs: "config.change",
      },
      { id: "alerts.change", label: "Change alerts", hint: "What's watched, and who is told", needs: "alerts.see" },
      { id: "machine.update", label: "Update the agent" },
      { id: "machine.rename", label: "Rename" },
    ],
  },
  {
    name: "The fleet",
    ticks: [
      { id: "viewers.see", label: "See who is connected" },
      { id: "activity.see", label: "See activity", hint: "What was done, and by whom" },
      { id: "access.see", label: "See who has access", hint: "People, groups and what they may do" },
      {
        id: "access.share",
        label: "Share one machine",
        hint: "With one person, at most what they have themselves",
        needs: "access.see",
      },
      {
        id: "access.people",
        label: "Put people in groups",
        hint: "And take them out. Only in groups with nothing more than they have",
        needs: "access.see",
        wide: true,
      },
      {
        id: "access.groups",
        label: "Change groups",
        hint: "Make them, what they may do and what they cover",
        needs: "access.see",
        wide: true,
      },
      {
        id: "access.own",
        label: "Own permissions only",
        hint: "Say which groups from above reach a machine or a fleet inside. Only groups with nothing more than they have",
        needs: "access.see",
        wide: true,
      },
      { id: "machines.add", label: "Add machines", wide: true },
      { id: "machines.move", label: "Move machines", hint: "Between fleets, with this on both sides", wide: true },
      { id: "machines.remove", label: "Remove machines" },
      { id: "fleets.create", label: "Create fleets inside", hint: "And rename them", wide: true },
      { id: "fleets.remove", label: "Remove fleets", hint: "Once empty", wide: true },
    ],
  },
];

const TICKS = SECTIONS.flatMap(({ ticks }) => ticks);

type Fits = (feature: Feature) => boolean;

interface AccountTick {
  name: AccountPermission;
  label: string;
  hint?: string;
  needs?: AccountPermission | "health.processes";
  feature: Feature;
  // Never as System.
  peoples?: boolean;
}

export const ACCOUNT_TICKS: AccountTick[] = [
  { name: "terminal.open", label: "Terminal", feature: "shell" },
  { name: "scripts.run", label: "Run scripts", hint: "The same as a terminal", feature: "shell" },
  { name: "files.see", label: "See the drop folder", feature: "files", peoples: true },
  { name: "files.get", label: "Get files", hint: "Out of the drop folder", needs: "files.see", feature: "files", peoples: true },
  { name: "files.send", label: "Send files", hint: "Into the drop folder", feature: "files", peoples: true },
  { name: "health.end", label: "End processes", hint: "Those of the account", needs: "health.processes", feature: "metrics" },
];

const WHOSE: Record<"user" | "named" | "password" | "any" | "system", string> = {
  user: "Whoever is at the computer, with all their files",
  named: "Signed in or not. On Linux, one with sudo and no password is as good as root",
  password: "Those they know the password of, on a domain too. The computer checks it each time they come. Not for schedules",
  any: "Every person's, without their password. On Linux, one with sudo and no password is as good as root",
  system: "Root on Linux, where the machine allows it. It can't be fully taken back: they could leave themselves another way in",
};

function accountSection(whose: Whose): AccountSection {
  const name = nameOf(whose);
  const kind = name !== null ? "named" : (whose as "user" | "password" | "any" | "system");
  const names = {
    user: "As the signed-in user",
    named: `As ${name}`,
    password: "As any account, with its password",
    any: "As any account",
    system: "As System",
  };
  const ticks = ACCOUNT_TICKS.filter(({ name: permission, peoples }) =>
    whose === "system" ? peoples !== true : whose !== "password" || permission !== "health.end",
  );
  return {
    whose,
    name: names[kind],
    hint: WHOSE[kind],
    ticks: ticks.map(({ name: permission, label, hint, needs, feature }) => ({
      id: `${permission}@${whose}`,
      label: whose === "system" && permission === "health.end" ? "End any process" : label,
      hint: whose === "system" && permission === "health.end" ? "The computer's own too" : hint,
      needs: needs === undefined || needs === "health.processes" ? needs : `${needs}@${whose}`,
      feature,
    })),
  };
}

// The names there's something of among these.
export function accountsIn(permissions: readonly string[]): string[] {
  const names = permissions.flatMap((permission) => nameOf(permission.slice(permission.indexOf("@") + 1)) ?? []);
  return [...new Set(names)].sort();
}

// What there is to tick for each account: `names` are those by name.
export function accountSections(names: readonly string[], fits: Fits): AccountSection[] {
  return (["user", ...names.map(named), "password", "any", "system"] as const)
    .map(accountSection)
    .map((section) => ({ ...section, ticks: section.ticks.filter(({ feature }) => feature === undefined || fits(feature)) }))
    .filter(({ ticks }) => ticks.length > 0);
}

// Why a name can't be added; null if it can.
export function nameProblem(name: string): string | null {
  if (["root", "system", "nt authority\\system"].includes(name.toLowerCase())) return "That's System, which has ticks of its own.";
  // They go in a list with commas, sealed as text of so many bytes.
  if (/[,\p{Cc}]/u.test(name) || new TextEncoder().encode(name).length > 200) return "No account is called that.";
  return null;
}

const VIEW = ["screen.watch", "screen.sound", "clipboard.read"];
const FILES = ["files.see@user", "files.get@user", "files.send@user"];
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
  // In plain words, for whoever chooses.
  hint: string;
  // What it's nothing without.
  feature?: Feature;
  permissions: string[];
}

export const SETS: Preset[] = [
  { name: "Can watch", hint: "The screen and its sound, and copying from it", feature: "screen", permissions: VIEW },
  {
    name: "Can control",
    hint: "That, with mouse and keyboard, files and power",
    feature: "screen",
    permissions: CONTROL,
  },
  { name: "Terminal only", hint: "Terminals, scripts and files, without the screen", permissions: [...TERMINAL, ...FILES] },
  { name: "Health only", hint: "How it's doing, and its alerts", permissions: HEALTH },
  {
    name: "Full control",
    hint: "All it takes to use it and look after it, as whoever is signed in",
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
  {
    name: "Everything",
    hint: "As any account and as System too, with its settings and who else gets in",
    permissions: EVERYTHING,
  },
];

// What there is to tick on a machine, by what it has; or, `wide`, on a fleet.
export function sectionsFor(fits: Fits, wide = false): Section[] {
  return SECTIONS.filter(({ feature }) => feature === undefined || fits(feature)).map((section) => ({
    ...section,
    ticks: section.ticks.filter((tick) => (tick.feature === undefined || fits(tick.feature)) && (wide || tick.wide !== true)),
  }));
}

// The sets there are for it, without what it doesn't have.
export function setsFor(fits: Fits): Preset[] {
  const sections = [...sectionsFor(fits), ...accountSections([], fits)];
  const there = new Set<string>(sections.flatMap(({ ticks }) => ticks.map(({ id }) => id)));
  return SETS.filter(({ feature }) => feature === undefined || fits(feature))
    .map((set) => ({ ...set, permissions: set.permissions.filter((id) => id.startsWith("*") || there.has(id)) }))
    .filter(({ permissions }) => permissions.length > 0);
}

// What's chosen at first, for somebody who has `most` to give: nothing that opens
// a terminal.
export const firstSet = (fits: Fits, most?: Permissions): string[] =>
  setsFor(fits).find(({ permissions }) => {
    const set = new Permissions(new Set(permissions));
    return !set.hasAsAny("terminal.open") && most?.includes(set) !== false;
  })?.permissions ?? [];

const same = (one: readonly string[], other: readonly string[]): boolean =>
  one.length === other.length && one.every((permission) => other.includes(permission));

// Every one there is, each by itself.
function each(permissions: readonly string[]): Set<string> {
  return new Set(
    permissions.flatMap((permission) => {
      if (permission === "*") return TICKS.map(({ id }) => id as string);
      if (!permission.startsWith("*@")) return [permission];
      const whose = permission.slice(2) as Whose | "*";
      return (whose === "*" ? (["any", "system"] as const) : [whose]).flatMap((one) => accountSection(one).ticks.map(({ id }) => id));
    }),
  );
}

function needsOf(id: string): string | undefined {
  const at = id.indexOf("@");
  if (at < 0) return TICKS.find((tick) => tick.id === id)?.needs;
  return accountSection(id.slice(at + 1) as Whose).ticks.find((tick) => tick.id === id)?.needs;
}

const includes = (permissions: Iterable<string>, id: string): boolean => new Permissions(new Set(permissions)).has(id);

// Whether it's had only because "any account" is: it goes with that tick.
export const implied = (permissions: readonly string[], id: string): boolean =>
  id.includes("@") && includes(permissions, id) && !each(permissions).has(id);

// With a tick changed, and what goes with it: "Mouse and keyboard" ticks
// "Watch the screen", and goes when that does.
export function ticked(permissions: readonly string[], id: Permission, on: boolean): string[] {
  const all = each(permissions);
  if (on === all.has(id)) return [...permissions];
  if (on) {
    for (let next: string | undefined = id; next !== undefined; next = needsOf(next)) {
      if (!includes(all, next)) all.add(next);
    }
  } else {
    const unmet = (one: string): boolean => {
      const need = needsOf(one);
      return need !== undefined && !includes(all, need);
    };
    // Those that did without before still do.
    const kept = [...all].filter((one) => !unmet(one));
    all.delete(id);
    for (let gone: string[] | null = null; gone === null || gone.length > 0; ) {
      gone = kept.filter((one) => all.has(one) && unmet(one));
      for (const one of gone) all.delete(one);
    }
  }
  return [...all];
}

// All there is as an account, taken away.
export const withoutAccount = (permissions: readonly string[], name: string): string[] =>
  permissions.filter((permission) => !permission.endsWith(`@account:${name}`));

const PARTS: readonly (readonly [string, readonly string[]])[] = [
  ["Screen", ["screen", "clipboard"]],
  ["Files", ["files"]],
  ["Terminal and scripts", ["terminal", "scripts"]],
  ["Health", ["health", "alerts.see"]],
  ["Power", ["power"]],
  ["The machine", ["config", "machine.", "alerts.change"]],
  ["The fleet", ["viewers", "activity", "access", "machines", "fleets"]],
];

const setOf = (permissions: readonly string[], fits: Fits): string | undefined =>
  [...SETS, ...setsFor(fits)].find((set) => same(permissions, set.permissions))?.name;

// Each has all of those after it.
const LEVELS = ["Everything", "Full control", "Can control", "Can watch"];

// For where there's little room: the set it is or the largest that's in it, with
// a plus if there's more to it; or the parts. Empty if there's nothing that this
// machine has.
export function levelOf(permissions: readonly string[], fits: Fits = () => true): string {
  const has = new Permissions(new Set(permissions));
  if (has.has("*@*")) return "Owner";
  const all = each(permissions);
  const sections = [...sectionsFor(fits, true), ...accountSections(accountsIn([...all]), fits)];
  const there = sections.flatMap(({ ticks }) => ticks.map(({ id }) => id as string)).filter((id) => all.has(id));
  const sets = setsFor(fits);
  const set = sets.find((set) => same(permissions, set.permissions) || same(there, set.permissions));
  if (set !== undefined) return set.name;
  const most = LEVELS.find((level) => sets.some(({ name, permissions }) => name === level && permissions.every((id) => has.has(id))));
  if (most === undefined) return there.length === 0 ? "" : summary(there, fits);
  return most === "Everything" ? most : `${most} +`;
}

// In a word or two: the set it is, or the parts there's something of.
export function summary(permissions: readonly string[], fits: Fits = () => true): string {
  const set = setOf(permissions, fits);
  if (set !== undefined) return set;
  const has = new Permissions(new Set(permissions));
  if (has.has("*@*")) return "Owner";
  const all = [...each(permissions)];
  const parts = PARTS.filter(([, names]) => all.some((id) => names.some((name) => id.startsWith(name)))).map(([part]) => part);
  if (parts.length === 0) return "None";
  // As the signed-in user goes without saying.
  const others = [
    ...accountsIn(all),
    ...(all.some((id) => id.endsWith("@password")) ? ["any account with its password"] : []),
    ...(all.some((id) => id.endsWith("@any")) ? ["any account"] : []),
    ...(all.some((id) => id.endsWith("@system")) ? ["System"] : []),
  ];
  const as = others.length === 0 ? "" : ` (${all.some((id) => id.endsWith("@user")) ? "also " : ""}as ${others.join(", ")})`;
  return `${parts.length === PARTS.length ? "A bit of everything" : parts.join(", ")}${as}`;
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

export const mayAs = (machine: Pick<Machine, "permissions">, name: AccountPermission, whose: Whose): boolean =>
  permissionsOf(machine).has(`${name}@${whose}`);

// Those they give the password of, and no others.
export const mayWithPassword = (machine: Pick<Machine, "permissions">, name: AccountPermission): boolean =>
  mayAs(machine, name, "password") && !mayAs(machine, name, "any");

// Whether that account takes its password first.
export const takesPassword = (machine: Pick<Machine, "permissions">, name: AccountPermission, account: Account): boolean =>
  nameOf(account) !== null && !mayAs(machine, name, account) && mayWithPassword(machine, name);

export const mayOpenTerminals = (machine: Pick<Machine, "permissions">): boolean =>
  permissionsOf(machine).hasAsAny("terminal.open");
export const mayRunScripts = (machine: Pick<Machine, "permissions">): boolean =>
  permissionsOf(machine).hasAsAny("scripts.run");
export const mayUseFiles = (machine: Pick<Machine, "permissions">): boolean =>
  (["files.see", "files.get", "files.send"] as const).some((name) => permissionsOf(machine).hasAsAny(name)) ||
  may(machine, "files.drop");

// Whose files are shown first.
export function filesAccount(machine: Pick<Machine, "permissions">): Account {
  const as = (account: Account): boolean =>
    (["files.see", "files.get", "files.send"] as const).some((name) => mayAs(machine, name, account));
  const [first] = accountsIn(machine.permissions).map(named).filter(as);
  return as("user") ? "user" : (first ?? "user");
}
