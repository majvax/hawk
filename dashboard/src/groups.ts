// Fleets inside fleets, and groups, as the Fleets page shows them: worked out
// from a top fleet's list (security/fleet.ts), which has the last word. Pure,
// so it's tested on its own.
import { accountLabel } from "./accounts.js";
import { type Section, type Whose, accountSections, accountsIn, sectionsFor } from "./permissions.js";
import { type Fleet, type Group, type Member, type Own, Permissions, type Place } from "./security/fleet.js";

export interface Node {
  id: string;
  name: string;
  // 0 for the top one.
  depth: number;
  // Right in it, and with those inside.
  machines: number;
  all: number;
}

const byName = <T extends { name: string }>(a: T, b: T): number => a.name.localeCompare(b.name);

// Each fleet followed by those inside it.
export function treeOf(fleet: Fleet): Node[] {
  const own = new Map<string, number>();
  for (const { fleet: id } of fleet.machines.values()) own.set(id, (own.get(id) ?? 0) + 1);
  const from = (id: string, depth: number): Node[] => {
    const inside = [...fleet.fleets]
      .filter(([, { parent }]) => parent === id)
      .map(([id, { name }]) => ({ id, name }))
      .sort(byName)
      .flatMap((inner) => from(inner.id, depth + 1));
    const machines = own.get(id) ?? 0;
    const all = inside.filter((node) => node.depth === depth + 1).reduce((sum, node) => sum + node.all, machines);
    return [{ id, name: fleet.fleets.get(id)?.name ?? "", depth, machines, all }, ...inside];
  };
  return from(fleet.id, 0);
}

// It and those above, the top one first.
export function above(fleet: Fleet, id: string): string[] {
  const all: string[] = [];
  for (let next: string | null | undefined = id; typeof next === "string"; next = fleet.fleets.get(next)?.parent) {
    all.unshift(next);
  }
  return all;
}

// "Company / Paris".
export const pathOf = (fleet: Fleet, id: string): string =>
  above(fleet, id)
    .map((id) => fleet.fleets.get(id)?.name ?? "")
    .join(" / ");

// All that's in a fleet, with those inside it.
export const machinesIn = (fleet: Fleet, id: string): string[] =>
  [...fleet.machines].filter(([, machine]) => above(fleet, machine.fleet).includes(id)).map(([id]) => id);

// What a group that covers this gets to; its id is null for one that's new.
export const machinesOf = (fleet: Fleet, group: string | null, covers: ReadonlySet<Place>): string[] =>
  [...fleet.machines.keys()].filter((id) => fleet.reaches(group, covers, `machine:${id}`));

// The groups that cover what a place is in, by name, and would reach it by
// that, whether they do or not. Those that cover the place itself always do.
export function comingTo(fleet: Fleet, place: Place): { id: string; group: Group; from: string }[] {
  const said = fleet.own(place);
  if (said === null) return [];
  return reaching(fleet, `fleet:${said.above}`)
    .filter(({ group }) => !group.covers.has(place))
    .map(({ id, group, from }) => ({ id, group, from: from ?? said.above }));
}

// Where a group that covers this would get to, if it weren't for a place that
// has only permissions of its own.
export function keptOutOf(fleet: Fleet, group: string | null, covers: ReadonlySet<Place>): Place[] {
  const places: Place[] = [
    ...[...fleet.fleets.keys()].map((id): Place => `fleet:${id}`),
    ...[...fleet.machines.keys()].map((id): Place => `machine:${id}`),
  ];
  return places.filter((place) => {
    const said = fleet.own(place);
    return said !== null && fleet.reaches(group, covers, `fleet:${said.above}`) && !fleet.reaches(group, covers, place);
  });
}

// What the list calls it (security/fleet.ts).
export const ownFields = (place: Place, own: Own): [string, string][] => [
  ["place", place],
  ["on", own === null ? "0" : "1"],
  ["kept", [...(own ?? [])].sort().join(",")],
];

export interface Reaching {
  id: string;
  group: Group;
  // The fleet above that it comes from; null if it covers this one itself.
  from: string | null;
}

// The groups that reach a place, by name; shares aren't among them.
export function reaching(fleet: Fleet, place: Place): Reaching[] {
  const all: Reaching[] = [];
  const id = place.slice(place.indexOf(":") + 1);
  const start = place.startsWith("machine:") ? fleet.machines.get(id)?.fleet : id;
  const places = start === undefined ? [] : above(fleet, start).reverse();
  for (const [id, group] of fleet.groups) {
    if (group.name === null || !fleet.reaches(id, group.covers, place)) continue;
    const from = group.covers.has(place) ? null : (places.find((above) => group.covers.has(`fleet:${above}`)) ?? null);
    all.push({ id, group, from });
  }
  return all.sort((a, b) => (a.group.name ?? "").localeCompare(b.group.name ?? ""));
}

const current = ({ from, until }: Member, now: number): boolean => (from === null || from <= now) && (until === null || now < until);

export interface Person {
  key: string;
  address: string;
  // By name; "Owner", or "Shared" for a share.
  through: string[];
}

// Everyone who may do anything there now, by address.
export function peopleAt(fleet: Fleet, place: Place, now: number): Person[] {
  const people = new Map<string, Person>([
    [fleet.owner, { key: fleet.owner, address: fleet.ownerAddress, through: ["Owner"] }],
  ]);
  for (const [id, group] of fleet.groups) {
    if (!fleet.reaches(id, group.covers, place)) continue;
    for (const [key, member] of group.people) {
      if (!current(member, now)) continue;
      const person = people.get(key) ?? { key, address: member.address, through: [] };
      const name = group.name ?? "Shared";
      if (!person.through.includes(name)) person.through.push(name);
      people.set(key, person);
    }
  }
  return [...people.values()].sort((a, b) => a.address.localeCompare(b.address));
}

export interface Reason {
  section: string;
  labels: string[];
  // What gives them.
  through: string[];
}

// What someone may do there now, part by part, with where it comes from: those
// of a part that come from the same are together.
export function reasons(fleet: Fleet, person: string, place: Place, now: number): Reason[] {
  if (person === fleet.owner) return [{ section: "Everything", labels: [], through: ["Owner"] }];
  const reached = [...fleet.groups].filter(([id, group]) => {
    const member = group.people.get(person);
    return member !== undefined && current(member, now) && fleet.reaches(id, group.covers, place);
  });
  const groups = reached.map(([, group]) => group);
  const names = [...new Set(groups.flatMap(({ permissions }) => accountsIn(permissions.list())))].sort();
  const wide = place.startsWith("fleet:");
  const sections: Section[] = [...sectionsFor(() => true, wide), ...accountSections(names, () => true)];
  return sections.flatMap(({ name: section, ticks }) => {
    const rows = new Map<string, Reason>();
    for (const { id, label } of ticks) {
      const all = groups.filter(({ permissions }) => permissions.has(id)).map(({ name }) => name ?? "Shared");
      if (all.length === 0) continue;
      const through = [...new Set(all)].sort();
      const row = rows.get(through.join("\n")) ?? { section, labels: [], through };
      row.labels.push(label);
      rows.set(through.join("\n"), row);
    }
    return [...rows.values()];
  });
}

// "Paris, Lyon and 2 machines".
export function coversText(fleet: Fleet, covers: ReadonlySet<Place>, machineName: (id: string) => string | null): string {
  const id = (place: Place): string => place.slice(place.indexOf(":") + 1);
  const all = [...covers];
  const fleets = all.filter((place) => place.startsWith("fleet:")).map((place) => fleet.fleets.get(id(place))?.name ?? "");
  const machines = all.filter((place) => place.startsWith("machine:")).map((place) => machineName(id(place)));
  const named = machines.filter((name) => name !== null);
  const which = named.length === machines.length && named.length <= 2 ? named.sort() : [counted(machines.length, "machine")];
  return listed([...fleets.sort((a, b) => a.localeCompare(b)), ...(machines.length === 0 ? [] : which)]);
}

export const counted = (count: number, what: string, many = `${what}s`): string => `${count} ${count === 1 ? what : many}`;

export const listed = (all: readonly string[]): string =>
  all.length < 2 ? (all[0] ?? "") : `${all.slice(0, -1).join(", ")} and ${all[all.length - 1]}`;

// What someone has in all of these places alike: the most they may give there.
export function mostAt(fleet: Fleet, person: string, places: Iterable<Place>, now: number): Permissions {
  const each = [...places].map((place) => fleet.permissions(person, place, now));
  const all = new Set(each.flatMap((held) => held.list()));
  return new Permissions(new Set([...all].filter((one) => each.every((held) => held.has(one)))));
}

// What it comes to, in words, the most that can be done first.
export function phrases(may: Permissions): string[] {
  const all = may.list();
  const whose: Whose[] = ["system", "any", "password", "user", ...accountsIn(all).map((name) => `account:${name}` as const)];
  const called = (one: Whose): string =>
    one === "system" ? "System" : one === "any" ? "any account" : one === "password" ? "any account they know the password of" : one === "user" ? "the signed-in user" : accountLabel(one, []);
  const as = (name: string): string =>
    listed(
      whose
        // Files are never System's.
        .filter((one) => may.has(`${name}@${one}`) && (one !== "system" || !name.startsWith("files.")))
        .filter((one) => one === "system" || one === "any" || !may.has(`${name}@any`))
        .map(called),
    );
  // Those done as the same accounts are said together.
  const does = new Map<string, string[]>();
  for (const [what, name] of [
    ["open a terminal", "terminal.open"],
    ["run scripts", "scripts.run"],
    ["get files", "files.get"],
    ["send files", "files.send"],
    ["end processes", "health.end"],
  ] as const) {
    if (as(name) !== "") does.set(as(name), [...(does.get(as(name)) ?? []), what]);
  }
  const some = (what: string, ...names: string[]): string[] => (names.some((name) => may.has(name)) ? [what] : []);
  return [
    ...[...does].map(([as, what]) => `${listed(what)} as ${as}`),
    ...(may.has("screen.control") ? ["use the mouse and keyboard"] : some("watch the screen", "screen.watch")),
    ...some("give others access", "access.groups", "access.people", "access.share", "access.own"),
    ...some("add, move or remove machines", "machines.add", "machines.move", "machines.remove"),
    ...some("change the fleets inside", "fleets.create", "fleets.remove"),
    ...(may.has("config.loosen") ? ["change what the machines allow"] : some("change the config", "config.change")),
    ...some("use the power menu", "power.shut-down", "power.restart", "power.sleep", "power.sign-out", "power.lock"),
    ...some("see who does what", "activity.see", "viewers.see", "access.see"),
    ...some("see how it's doing", "health.numbers", "health.processes", "health.hardware", "health.programs", "alerts.see"),
    ...(may.has("*") ? ["do what a later Hawk adds"] : []),
  ];
}

// Said before it's signed: "This lets ana@example.com open a terminal as any
// account on 14 machines."
export function said(who: string, may: Permissions, machines: number): string {
  const what = phrases(may);
  const where = counted(machines, "machine");
  return what.length === 0 ? `This lets ${who} see ${where} in their list, and no more.` : `This lets ${who} ${listed(what)} on ${where}.`;
}
