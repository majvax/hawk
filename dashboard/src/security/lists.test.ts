// A browser with a fleet: against a relay and a key store that are only what
// it asks of them.
import { afterAll, beforeAll, beforeEach, describe, expect, test } from "bun:test";

import type { Machine } from "../protocol.js";
import { exportPublicKey, generateSigningKey, sign, toBase64 } from "./crypto.js";
import { Fleet, Refused } from "./fleet.js";

(globalThis as { window?: unknown }).window ??= globalThis;
const { binding, checkEnrollment, codeHash, createEnrollment, trustMachine } = await import("./e2e.js");
const { setStepUpHandler } = await import("../api.js");
const lists = await import("./lists.js");

type Signed = { statement: string; signature: string };

// --- The key store ------------------------------------------------------------

let stored = new Map<string, Map<unknown, unknown>>();
const KEYS: Record<string, string> = { enrollments: "codeHash", contacts: "email" };
const fakeStore = {
  open: () => {
    const request: Record<string, unknown> = {
      result: {
        close: () => {},
        transaction: (name: string) => {
          const entries = stored.get(name) ?? new Map<unknown, unknown>();
          stored.set(name, entries);
          const transaction: { oncomplete?: () => void; objectStore: () => unknown } = {
            objectStore: () => ({
              get: (key: unknown) => ({ result: entries.get(key) }),
              delete: (key: unknown) => ({ result: void entries.delete(key) }),
              put: (value: Record<string, unknown>, key?: unknown) =>
                ({ result: void entries.set(key ?? value[KEYS[name]!], value) }),
            }),
          };
          queueMicrotask(() => transaction.oncomplete?.());
          return transaction;
        },
      },
    };
    queueMicrotask(() => (request["onsuccess"] as () => void)());
    return request;
  },
};

// --- The relay ----------------------------------------------------------------

let kept = new Map<string, Signed[]>();
let caller = "";
let asked: string[] = [];
let steppedUp = true;
let beforeChange: (() => Promise<void>) | null = null; // somebody else is quicker

async function relay(url: string, init: RequestInit): Promise<Response> {
  const { pathname, searchParams } = new URL(url, "http://relay");
  const body = init.body === undefined ? null : (JSON.parse(init.body as string) as Record<string, unknown>);
  asked.push(`${init.method} ${pathname}`);
  const refuse = (status: number, extra: object = {}): Response => Response.json({ error: "no", ...extra }, { status });
  if (pathname === "/api/fleets" && init.method === "GET") {
    const all = await Promise.all([...kept.values()].map(async (changes) => (await Fleet.read(changes)).fleet!));
    return Response.json(all.map((fleet) => ({ id: fleet.id, number: fleet.number, mine: fleet.owner === caller, used: [] })));
  }
  if (pathname === "/api/fleets") {
    const fleet = await Fleet.start(body as unknown as Signed);
    kept.set(fleet.id, [body as unknown as Signed]);
    return Response.json({ id: fleet.id, number: 1, mine: true, used: [] });
  }
  if (pathname === "/api/company") return new Response(null, { status: 204 });
  if (pathname === "/api/machines/enroll") return Response.json({ expiresAt: "2030-01-01T00:00:00Z", relayPin: null });
  const id = /^\/api\/fleets\/([^/]+)\/changes$/.exec(pathname)?.[1];
  const changes = kept.get(id ?? "");
  if (changes === undefined) return refuse(404);
  if (init.method === "GET") return Response.json(changes.slice(Number(searchParams.get("after"))));
  if (!steppedUp) return refuse(403, { stepUp: true });
  const other = beforeChange;
  beforeChange = null;
  await other?.();
  const { refused } = await Fleet.read([...changes, body as unknown as Signed]);
  if (refused !== null) return refuse(refused === "order" ? 409 : 400);
  changes.push(body as unknown as Signed);
  return new Response(null, { status: 204 });
}

const real = { fetch: globalThis.fetch, indexedDB: globalThis.indexedDB };
beforeAll(() => Object.assign(globalThis, { fetch: relay, indexedDB: fakeStore }));
afterAll(() => Object.assign(globalThis, real));
beforeEach(() => {
  stored = new Map();
  kept = new Map();
  asked = [];
  steppedUp = true;
  setStepUpHandler(null);
});

// --- Accounts and machines ------------------------------------------------------

async function someone(email: string) {
  const pair = await generateSigningKey();
  const identity = { userId: 1, email, privateKey: pair.privateKey, publicKey: await exportPublicKey(pair.publicKey) };
  return { identity, key: toBase64(identity.publicKey) };
}

const machineOf = (patch: Partial<Machine>): Machine =>
  ({ id: "m1", ownerEmail: "kim@example.com", owner: true, fleet: null, enrollCodeHash: null, enrollBinding: null, ...patch }) as Machine;

// In that account's own fleet, made if need be.
async function addOwn(identity: Parameters<typeof lists.ownList>[0], machine: Machine): Promise<void> {
  const { fleet } = await lists.ownList(identity);
  await lists.addMachine(identity, machine, { fleet: fleet.id, into: fleet.id });
}

async function setting() {
  const kim = await someone("kim@example.com");
  caller = kim.key;
  const machineKey = (await someone("")).key;
  const added = machineOf({ publicKey: machineKey, owner: false });
  await addOwn(kim.identity, added);
  const [fleet] = kept.keys();
  return { kim, machineKey, machine: machineOf({ publicKey: machineKey, fleet: fleet! }) };
}

describe("fleets", () => {
  test("the first machine makes the fleet, once", async () => {
    const { kim, machine, machineKey } = await setting();
    const { fleet } = await lists.ownList(kim.identity);
    expect([kept.size, fleet.number, fleet.machines.get("m1")?.key]).toEqual([1, 2, machineKey]);
    expect(await trustMachine(kim.identity, machine)).toMatchObject({ ok: true, number: 2 });
  });

  test("someone else's change in between is read, and gone on from", async () => {
    const { kim, machine } = await setting();
    const elsewhere = { ...kim.identity }; // another device
    beforeChange = async () => void (await lists.change(elsewhere, machine.fleet!, "rename-fleet", [["id", machine.fleet!], ["name", "Attic"]]));
    expect(await lists.change(kim.identity, machine.fleet!, "add-fleet", [["id", "f2"], ["name", "Office"], ["parent", machine.fleet!]])).toBe("made");
    const { fleet } = await lists.readList(kim.identity, machine.fleet!);
    expect([fleet.number, fleet.fleets.get(machine.fleet!)?.name, fleet.fleets.get("f2")?.name]).toEqual([4, "Attic", "Office"]);
  });

  test("a share is given, changed and taken back; the list others hold stays as it was", async () => {
    const { kim, machine } = await setting();
    const ana = await someone("ana@example.com");
    const read = async () => (await lists.readList(kim.identity, machine.fleet!)).fleet;
    const fleet = await read();
    const given = { id: "s1", machine: "m1", person: ana.key, address: "ana@example.com", permissions: ["screen.watch"], from: null, until: 2_000_000_000, once: false };
    await lists.share(kim.identity, fleet, given);
    const after = await read();
    expect(lists.sharesOf(after, "m1")).toEqual([given]);
    expect(lists.sharesOf(fleet, "m1")).toEqual([]);
    await lists.share(kim.identity, after, { ...given, permissions: ["files.see@user"], until: null });
    const changed = await read();
    expect(lists.sharesOf(changed, "m1")).toEqual([{ ...given, permissions: ["files.see@user"], until: null }]);
    await lists.unshare(kim.identity, changed, given);
    expect(lists.sharesOf(await read(), "m1")).toEqual([]);
    await lists.removeMachine(kim.identity, machine);
    expect(await trustMachine(kim.identity, machine)).toEqual({ ok: false, reason: "not-listed" });
  });

  test("what takes a second person is proposed", async () => {
    const { kim, machine } = await setting();
    const id = machine.fleet!;
    expect(await lists.change(kim.identity, id, "second-person", [["machines", "1"], ["hours", "24"]])).toBe("made");
    expect(await lists.change(kim.identity, id, "rename-fleet", [["id", id], ["name", "Attic"]])).toBe("made");
    expect(await lists.change(kim.identity, id, "settings", [["id", id], ["settings", "+shell.enabled=true"]])).toBe("proposed");
    const { fleet } = await lists.readList(kim.identity, id);
    expect([...fleet.proposals.values()].map(({ kind }) => kind)).toEqual(["settings"]);
    expect(fleet.fleets.get(id)?.settings.size).toBe(0);
  });

  test("what isn't allowed isn't sent", async () => {
    const { machine } = await setting();
    const ana = await someone("ana@example.com");
    asked = [];
    await expect(lists.change(ana.identity, machine.fleet!, "remove-machine", [["id", "m1"]])).rejects.toThrow("you may not do that");
    expect(asked.filter((call) => call.startsWith("POST"))).toEqual([]);
  });

  test("a machine is trusted by its owner's list and the owner's key as first seen", async () => {
    const { machine } = await setting();
    const { identity } = await someone("ana@example.com");
    const theirs = { ...machine, owner: false };
    expect(await trustMachine(identity, machineOf({}))).toEqual({ ok: false, reason: "not-added" });
    expect(await trustMachine(identity, theirs)).toMatchObject({ ok: true });
    expect(await trustMachine(identity, { ...theirs, id: "m2" })).toEqual({ ok: false, reason: "not-listed" });
    expect(await trustMachine(identity, { ...theirs, ownerEmail: "lee@example.com" })).toEqual({ ok: false, reason: "not-theirs" });
    // The relay says it's this account's own, in a fleet with another key.
    expect(await trustMachine(identity, machine)).toEqual({ ok: false, reason: "owner-key-changed" });
    // The same address, with a new key.
    const [before] = kept.keys();
    const again = await someone("kim@example.com");
    caller = again.key;
    await addOwn(again.identity, machineOf({ publicKey: machine.publicKey }));
    const other = [...kept.keys()].find((id) => id !== before)!;
    expect(await trustMachine(identity, { ...theirs, fleet: other })).toEqual({ ok: false, reason: "owner-key-changed" });
  });

  test("a list that's older than before, or changed on the way, isn't gone by", async () => {
    const { kim, machine } = await setting();
    const changes = kept.get(machine.fleet!)!;
    const all = [...changes];
    changes.pop();
    // A page that's opened again: it only has what's stored.
    expect(await trustMachine({ ...kim.identity }, machine)).toEqual({ ok: false, reason: "older-list" });
    changes.push({ ...all[1]!, statement: all[1]!.statement.replace("id=m1", "id=m2") });
    expect(await trustMachine({ ...kim.identity }, machine)).toEqual({ ok: false, reason: "bad-list" });
    kept.set(machine.fleet!, all);
    expect(await trustMachine({ ...kim.identity }, machine)).toMatchObject({ ok: true });
  });

  test("many looking at once ask once", async () => {
    const { kim, machine } = await setting();
    asked = [];
    await Promise.all(Array.from({ length: 5 }, () => trustMachine(kim.identity, machine)));
    expect(asked).toHaveLength(1);
  });
});

describe("enrolling", () => {
  test("only the machine that had the code is added, with a second factor", async () => {
    const kim = await someone("kim@example.com");
    caller = kim.key;
    const { code } = await createEnrollment(kim.identity);
    const key = await someone("");
    const bound = toBase64(await binding(code, "hawk-enroll-machine-v1", key.identity.publicKey));
    const machine = machineOf({ owner: false, publicKey: key.key, enrollCodeHash: await codeHash(code), enrollBinding: bound });
    const other = { ...machine, publicKey: (await someone("")).key };
    expect(await checkEnrollment(kim.identity, other, true)).toBe("mismatch");
    expect(await checkEnrollment(kim.identity, { ...machine, enrollCodeHash: "another" }, true)).toBe("unknown");

    let prompts = 0;
    setStepUpHandler(async () => {
      prompts += 1;
      return (steppedUp = true);
    });
    steppedUp = false;
    expect(await checkEnrollment(kim.identity, machine, false)).toBe("confirm");
    expect(prompts).toBe(0);
    expect(await checkEnrollment(kim.identity, machine, true)).toBe("added");
    expect(prompts).toBe(1);
    const { fleet } = await lists.ownList(kim.identity);
    expect(fleet.machines.get("m1")).toEqual({ key: key.key, fleet: fleet.id, own: null });
    // The code is no use any more.
    expect(await checkEnrollment(kim.identity, machine, true)).toBe("unknown");
  });

  test("it goes in the fleet its code was made for", async () => {
    const { kim, machine } = await setting();
    const top = machine.fleet!;
    await lists.change(kim.identity, top, "add-fleet", [["id", "paris"], ["name", "Paris"], ["parent", top]]);
    const { code } = await createEnrollment(kim.identity, { fleet: top, into: "paris" });
    const key = await someone("");
    const enrollBinding = toBase64(await binding(code, "hawk-enroll-machine-v1", key.identity.publicKey));
    const added = machineOf({ id: "m2", publicKey: key.key, enrollCodeHash: await codeHash(code), enrollBinding });
    expect(await checkEnrollment(kim.identity, added, true)).toBe("added");
    const { fleet } = await lists.readList(kim.identity, top);
    expect(fleet.machines.get("m2")).toEqual({ key: key.key, fleet: "paris", own: null });
  });
});

test("a setup file's key is in the list by its public half alone", async () => {
  const kim = await someone("kim@example.com");
  caller = kim.key;
  const { fleet, first } = await lists.ownList(kim.identity);
  const until = lists.unixSeconds() + 3600;
  const { text, made } = await lists.addKey(kim.identity, { fleet: fleet.id, into: fleet.id }, { name: "Desks", machines: 500, until });
  expect([made, text.startsWith(`hawk-key-1.${fleet.id}.`)]).toEqual(["made", true]);
  const list = await lists.readList(kim.identity, fleet.id);
  const key = [...list.fleet.keys.values()][0]!;
  expect(key).toMatchObject({ name: "Desks", into: fleet.id, by: kim.key, machines: 500, used: 0, until });
  expect(list.first).toEqual(first);
  const inFile = Buffer.from(text.split(".").at(-1)!, "base64url");
  expect(Buffer.from(key.key, "base64").subarray(1)).toEqual(inFile.subarray(0, 64));
  expect(JSON.stringify([...kept.values()])).not.toContain(inFile.subarray(64).toString("base64").slice(0, 40));
});

describe("a company's fleet", () => {
  const company = { name: "Example, Inc.", sites: ["Paris", "Lyon"] };
  const inside = async (identity: Awaited<ReturnType<typeof someone>>["identity"]) => {
    const { fleet } = await lists.ownList(identity);
    const [top, ...sites] = [...fleet.fleets.values()].sort((a, b) => Number(a.parent !== null) - Number(b.parent !== null));
    expect(sites.every(({ parent }) => parent === fleet.id)).toBe(true);
    return [top!.name, ...sites.map(({ name }) => name)];
  };

  test("has its name and one inside for each site, and is then forgotten", async () => {
    const kim = await someone("kim@example.com");
    caller = kim.key;
    await lists.setUpCompany(kim.identity, company);
    expect(await inside(kim.identity)).toEqual(["Example, Inc.", "Paris", "Lyon"]);
    expect(asked.at(-3)).toBe("DELETE /api/company");
  });

  test("goes on from where it stopped", async () => {
    const kim = await someone("kim@example.com");
    caller = kim.key;
    const { fleet } = await lists.ownList(kim.identity);
    await lists.change(kim.identity, fleet.id, "add-fleet", [["id", "lyon"], ["name", "Lyon"], ["parent", fleet.id]]);
    steppedUp = false;
    await expect(lists.setUpCompany(kim.identity, company)).rejects.toThrow();
    expect(asked).not.toContain("DELETE /api/company");
    steppedUp = true;
    await lists.setUpCompany(kim.identity, company);
    expect(await inside(kim.identity)).toEqual(["Example, Inc.", "Lyon", "Paris"]);
  });
});

test("a change nobody signed right is refused with why", async () => {
  const pair = await generateSigningKey();
  const signature = toBase64(await sign(pair.privateKey, "x"));
  await expect(Fleet.start({ statement: "x", signature })).rejects.toBeInstanceOf(Refused);
});
