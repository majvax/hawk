// The lists of changes (fleet.ts) of the fleets this account is in: read from
// the relay, and added to. client/src/fleets.rs does the same.
import * as api from "../api.js";
import type { Company } from "../company.js";
import type { Machine } from "../protocol.js";
import { randomBytes, sign, toBase64 } from "./crypto.js";
import { Fleet, type Refusal, Refused, createFleet } from "./fleet.js";
import type { Identity } from "./keys.js";
import { newestChange, rememberChange } from "./keystore.js";
import { makeSetupKey } from "./setupKey.js";

// How often a change is made again because somebody else's came first.
const TRIES = 5;

const REFUSED: Record<Refusal, string> = {
  malformed: "it isn't written as it should be",
  signature: "it isn't signed by who it says",
  order: "the fleet was changed meanwhile",
  unknown: "it was made by a newer Hawk",
  unfit: "it's about something that isn't there, or is already",
  "not allowed": "you may not do that",
  "second person": "it takes a second person",
};

// A list that's not to be gone by. "older": it had more changes when this
// browser last saw it.
export class BadList extends Error {
  constructor(readonly why: Refusal | "older") {
    super(
      why === "older"
        ? "the relay shows an older list of changes than this browser has seen"
        : `the relay sent a list of changes that doesn't hold up: ${REFUSED[why]}`,
    );
  }
}

export interface List {
  fleet: Fleet;
  // What a machine is given to know the fleet by.
  first: api.SignedStatement;
}

// As of when it was last read, and the reading that's going on.
interface Known {
  list: List | null;
  reading: Promise<List> | null;
}

// Signing in again starts over.
const all = new WeakMap<Identity, Map<string, Known>>();

function known(identity: Identity, id: string): Known {
  const lists = all.get(identity) ?? new Map<string, Known>();
  all.set(identity, lists);
  const entry = lists.get(id) ?? { list: null, reading: null };
  lists.set(id, entry);
  return entry;
}

export const unixSeconds = (): number => Math.floor(Date.now() / 1000);

export const newId = (): string => Array.from(randomBytes(16), (byte) => byte.toString(16).padStart(2, "0")).join("");

async function signed(identity: Identity, statement: string): Promise<api.SignedStatement> {
  return { statement, signature: toBase64(await sign(identity.privateKey, statement)) };
}

// That fleet as of now. Nobody changes what this gives.
export function readList(identity: Identity, id: string): Promise<List> {
  const entry = known(identity, id);
  entry.reading ??= (async () => {
    const before = entry.list;
    const changes = await api.fleetChanges(id, before?.fleet.number ?? 0);
    let list = before;
    try {
      for (const change of changes) {
        if (list === null) {
          list = { fleet: await Fleet.start(change), first: change };
        } else {
          if (list === before) list = { ...list, fleet: list.fleet.copy() };
          await list.fleet.add(change);
        }
      }
    } catch (error) {
      if (error instanceof Refused) throw new BadList(error.why);
      throw error;
    }
    if (list?.fleet.id !== id) throw new BadList("unfit");
    if (list.fleet.number < (await newestChange(id))) throw new BadList("older");
    await rememberChange(id, list.fleet.number);
    entry.list = list;
    return list;
  })().finally(() => {
    entry.reading = null;
  });
  return entry.reading;
}

// This account's own, made if there's none yet. The first of `several`, once
// they've taken another over. One that's made is called `name`.
export async function ownList(identity: Identity, name = identity.email): Promise<List & { several: boolean }> {
  const key = toBase64(identity.publicKey);
  for (let tries = 0; ; tries++) {
    const mine = (await api.fleets()).filter((fleet) => fleet.mine);
    if (mine[0] !== undefined) {
      const list = await readList(identity, mine[0].id);
      if (list.fleet.owner !== key) throw new BadList("not allowed");
      return { ...list, several: mine.length > 1 };
    }
    const id = newId();
    const first = await signed(identity, createFleet(id, key, identity.email, name, unixSeconds()));
    try {
      await api.createFleet(first);
      return { ...(await readList(identity, id)), several: false };
    } catch (error) {
      // Another device or tab made it at the same moment.
      if (!(error instanceof api.ApiError && error.status === 409) || tries > 0) throw error;
    }
  }
}

// Whether a change counts now, or once somebody else agrees to it.
export type Made = "made" | "proposed";

// Signs a change and has the relay keep it, or proposes it if it takes a second
// person; again, after what somebody else
// changed meanwhile. It takes a second factor proved lately: `ask` is whether
// to ask for it now, or give up.
export async function change(
  identity: Identity,
  id: string,
  kind: string,
  fields: [string, string][],
  ask = true,
): Promise<Made> {
  const key = toBase64(identity.publicKey);
  let list = known(identity, id).list ?? (await readList(identity, id));
  for (let tries = 0; ; tries++) {
    const now = unixSeconds();
    const proposed = list.fleet.allows(key, kind, fields, now) === "with another";
    const next = proposed
      ? list.fleet.next(key, now, "propose", [["what", kind], ...fields])
      : list.fleet.next(key, now, kind, fields);
    const statement = await signed(identity, next);
    let refused: Refusal | null = null;
    try {
      // Before anyone else is asked: what isn't allowed isn't sent.
      await list.fleet.copy().add(statement);
    } catch (error) {
      if (!(error instanceof Refused)) throw error;
      refused = error.why;
    }
    if (refused === null) {
      try {
        await api.changeFleet(id, statement, ask);
        await readList(identity, id);
        return proposed ? "proposed" : "made";
      } catch (error) {
        if (!(error instanceof api.ApiError && error.status === 409) || tries >= TRIES) throw error;
      }
    }
    // What's known here may be behind.
    const before = list.fleet.number;
    list = await readList(identity, id);
    if (refused !== null && list.fleet.number === before) throw new Error(`This can't be changed: ${REFUSED[refused]}.`);
  }
}

// Makes the company's fleet, which is this account's own, with one inside for
// each site. What's there already stays, so it can be done again after it
// stopped halfway.
export async function setUpCompany(identity: Identity, { name, sites }: Company): Promise<void> {
  const { fleet } = await ownList(identity, name);
  const top = fleet.id;
  if (fleet.fleets.get(top)?.name !== name) await change(identity, top, "rename-fleet", [["id", top], ["name", name]]);
  const inside = new Set([...fleet.fleets.values()].filter(({ parent }) => parent === top).map((inner) => inner.name));
  for (const site of sites) {
    if (!inside.has(site)) await change(identity, top, "add-fleet", [["id", newId()], ["name", site], ["parent", top]]);
  }
  await api.forgetCompany();
}

// One person's access to one machine.
export interface Share {
  id: string;
  machine: string;
  person: string; // their public key (base64)
  address: string;
  permissions: string[];
  from: number | null; // unix seconds; null: right away
  until: number | null; // unix seconds; null: until it's taken back
  once: boolean; // it ends when they leave
}

// Those of a machine, by address.
export function sharesOf(fleet: Fleet, machine: string): Share[] {
  const shares: Share[] = [];
  for (const [id, group] of fleet.groups) {
    const [person] = group.people;
    if (group.name !== null || !group.covers.has(`machine:${machine}`) || person === undefined) continue;
    const [key, { address, from, until }] = person;
    const permissions = group.permissions.list();
    shares.push({ id, machine, person: key, address, permissions, from, until, once: group.once !== null });
  }
  return shares.sort((a, b) => a.address.localeCompare(b.address));
}

export function shareFields(fleet: Fleet, share: Share): [string, string][] {
  const time = (at: number | null): string => (at === null ? "-" : String(at));
  return [
    ["id", share.id],
    ["machine", share.machine],
    ["key", fleet.machines.get(share.machine)?.key ?? ""],
    ["person", share.person],
    ["address", share.address],
    ["permissions", share.permissions.join(",")],
    ["from", time(share.from)],
    ["until", time(share.until)],
    ["once", share.once ? "1" : "0"],
  ];
}

// Gives someone access, in place of the share with the same id if there is one.
export const share = (identity: Identity, fleet: Fleet, share: Share): Promise<Made> =>
  change(identity, fleet.id, "share", shareFields(fleet, share));

export const unshare = (identity: Identity, fleet: Fleet, share: Share): Promise<Made> =>
  change(identity, fleet.id, "remove-group", [["id", share.id]]);

// Where a machine goes: a top fleet, and the one inside, or that itself.
export interface Into {
  fleet: string;
  into: string;
}

// Puts a machine whose key is known to be its own in a fleet.
export async function addMachine(identity: Identity, machine: Machine, { fleet, into }: Into, ask = true): Promise<void> {
  if (machine.publicKey === null) throw new Error("this machine has no key; enroll it again");
  await change(
    identity,
    fleet,
    "add-machine",
    [
      ["id", machine.id],
      ["key", machine.publicKey],
      ["into", into],
    ],
    ask,
  );
}

// Makes a key that machines add themselves with. What this gives back is the
// only place its text is.
export async function addKey(
  identity: Identity,
  { fleet, into }: Into,
  terms: { name: string; machines: number; until: number },
): Promise<{ text: string; made: Made }> {
  const { first } = await readList(identity, fleet);
  const { text, publicKey } = await makeSetupKey(fleet, first);
  const made = await change(identity, fleet, "add-key", [
    ["id", newId()],
    ["name", terms.name],
    ["key", publicKey],
    ["into", into],
    ["machines", String(terms.machines)],
    ["until", String(terms.until)],
  ]);
  return { text, made };
}

export async function removeMachine(identity: Identity, machine: Machine): Promise<void> {
  if (machine.fleet === null) await api.removeNewMachine(machine.id);
  else await change(identity, machine.fleet, "remove-machine", [["id", machine.id]]);
}
