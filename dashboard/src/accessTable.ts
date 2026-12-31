// Who may do what on which machine, as the table of people and machines shows
// it: worked out from a top fleet's list (security/fleet.ts). Pure, so it's
// tested on its own.
import { describeLimits } from "./api.js";
import { levelOf } from "./permissions.js";
import type { Feature } from "./protocol.js";
import { type Fleet, type Group, type Member, Permissions, type Place } from "./security/fleet.js";
import type { Share } from "./security/lists.js";

type When = "now" | "later" | "over";

const whenOf = ({ from, until }: Pick<Member, "from" | "until">, now: number): When =>
  until !== null && until <= now ? "over" : from !== null && from > now ? "later" : "now";

export interface Access {
  // Now, by whatever way.
  may: Permissions;
  // What was given to them alone, there alone.
  share: (Share & { when: When }) | null;
  // Those they're in that get there, now or later.
  groups: { id: string; group: Group; member: Member; when: When }[];
}

// `used` are the shares for one visit that had it.
export function accessOf(fleet: Fleet, person: string, machine: string, now: number, used: readonly string[] = []): Access {
  const place: Place = `machine:${machine}`;
  const held = new Set<string>();
  const access: Access = { may: Permissions.everything, share: null, groups: [] };
  for (const [id, group] of fleet.groups) {
    const member = group.people.get(person);
    if (member === undefined || !fleet.reaches(id, group.covers, place)) continue;
    // The list doesn't know that a visit is over: the relay does.
    const when = used.includes(id) ? "over" : whenOf(member, now);
    if (when === "now") for (const permission of group.permissions.list()) held.add(permission);
    if (group.name === null) {
      const { address, from, until } = member;
      const permissions = group.permissions.list();
      const once = group.once !== null;
      access.share = { id, machine, person, address, permissions, from, until, once, when };
    } else if (when !== "over") access.groups.push({ id, group, member, when });
  }
  if (person !== fleet.owner) access.may = new Permissions(held);
  access.groups.sort((a, b) => (a.group.name ?? "").localeCompare(b.group.name ?? ""));
  return access;
}

// Everyone with something on any of these machines, now or later, or who is let
// into the fleet: its owner first, then by address.
export function peopleOf(
  fleet: Fleet,
  id: string,
  machines: readonly string[],
  now: number,
  used: readonly string[] = [],
): { key: string; address: string }[] {
  const people = new Map<string, string>();
  const places: Place[] = [`fleet:${id}`, ...machines.map((machine): Place => `machine:${machine}`)];
  for (const [id, group] of fleet.groups) {
    if (used.includes(id) || !places.some((place) => fleet.reaches(id, group.covers, place))) continue;
    for (const [key, member] of group.people) if (whenOf(member, now) !== "over") people.set(key, member.address);
  }
  people.delete(fleet.owner);
  return [
    { key: fleet.owner, address: fleet.ownerAddress },
    ...[...people].map(([key, address]) => ({ key, address })).sort((a, b) => a.address.localeCompare(b.address)),
  ];
}

export interface Cell {
  // Empty if there's nothing, or nothing this machine has.
  text: string;
  // Until when, and by which groups.
  note: string;
  // Not yet.
  later: boolean;
}

export function cellOf({ may, share, groups }: Access, fits: (feature: Feature) => boolean): Cell {
  const limits = share === null || share.when === "over" ? "" : describeLimits(share);
  const names = groups.map(({ group, member }) => {
    const limits = describeLimits({ ...member, once: false });
    return limits === "" ? (group.name ?? "") : `${group.name} ${limits}`;
  });
  const now = may.list();
  if (now.length > 0) return { text: levelOf(now, fits), note: [limits, ...names].filter(Boolean).join(" · "), later: false };
  const next = share?.when === "later" ? share.permissions : groups[0]?.group.permissions.list();
  if (next !== undefined) return { text: levelOf(next, fits), note: [limits, ...names].filter(Boolean).join(" · "), later: true };
  return { text: "", note: share === null ? "" : "Over", later: false };
}

// Those whose names have what's typed. What's typed can be of people or of
// machines: what it's nothing of stays whole.
export function finding<P, M>(
  text: string,
  people: readonly P[],
  machines: readonly M[],
  called: { person: (person: P) => string; machine: (machine: M) => string },
): { people: readonly P[]; machines: readonly M[] } {
  const wanted = text.trim().toLowerCase();
  const some = <T>(all: readonly T[], name: (one: T) => string): T[] => all.filter((one) => name(one).toLowerCase().includes(wanted));
  const found = { people: some(people, called.person), machines: some(machines, called.machine) };
  if (found.people.length === 0 && found.machines.length === 0) return found;
  return {
    people: found.people.length === 0 ? people : found.people,
    machines: found.machines.length === 0 ? machines : found.machines,
  };
}
