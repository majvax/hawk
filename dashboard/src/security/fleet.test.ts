// The examples every reader of a fleet's list is held to (see
// client/tests/make-fleet.ts).
import { expect, test } from "bun:test";

import examples from "../../../client/tests/fleet.json";
import { exportPublicKey, generateSigningKey, sign, toBase64 } from "./crypto.js";
import { Fleet, type Place, createFleet, writeSettings } from "./fleet.js";

const { base, cases } = examples;

for (const { name, new: fresh, changes, refused, may, settings } of cases) {
  test(name, async () => {
    const list = fresh ? changes : [...base, ...changes];
    const read = await Fleet.read(list);
    expect(read.refused as string | null).toBe(refused);
    expect(read.fleet?.number ?? 0).toBe(list.length - (refused === null ? 0 : 1));
    for (const { who, place, time, has, lacks } of may) {
      const held = read.fleet?.permissions(who, place as Place, time);
      expect(has.filter((permission) => !held?.has(permission))).toEqual([]);
      expect(lacks.filter((permission) => held?.has(permission))).toEqual([]);
    }
    for (const { fleet, are } of settings) {
      expect(writeSettings(read.fleet?.settings(fleet) ?? new Map())).toBe(are);
    }
  });
}

test("what it writes it reads", async () => {
  const pair = await generateSigningKey();
  const owner = toBase64(await exportPublicKey(pair.publicKey));
  const signed = async (statement: string) => ({ statement, signature: toBase64(await sign(pair.privateKey, statement)) });
  const fleet = await Fleet.start(await signed(createFleet("f1", owner, "kim@example.com", "Home", 2000)));
  // The owner's other device is behind.
  const inner = await signed(fleet.next(owner, 1000, "add-fleet", [["id", "f2"], ["name", "Attic"], ["parent", "f1"]]));
  await fleet.add(inner);
  expect([fleet.number, fleet.time, fleet.fleets.get("f2")?.name]).toEqual([2, 2000, "Attic"]);
  await expect(fleet.add(inner)).rejects.toThrow("order");
});
