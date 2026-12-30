import { expect, test } from "bun:test";

import { addressOf, offerOf, proposalText, proposalsFor, ruleText } from "./proposals.js";
import { exportPublicKey, generateSigningKey, sign, toBase64 } from "./security/crypto.js";
import { Fleet, createFleet } from "./security/fleet.js";

const NOW = 1_800_000_000;

async function person() {
  const pair = await generateSigningKey();
  return { key: toBase64(await exportPublicKey(pair.publicKey)), pair };
}

// Kim's, with Ana as an administrator: two machines in Paris, and the rule.
async function company() {
  const [kim, ana, eve] = [await person(), await person(), await person()];
  const signed = async (statement: string, by: typeof kim) => ({ statement, signature: toBase64(await sign(by.pair.privateKey, statement)) });
  const fleet = await Fleet.start(await signed(createFleet("top", kim.key, "kim@example.com", "Company", NOW), kim));
  const make = async (by: typeof kim, kind: string, fields: Record<string, string>) =>
    fleet.add(await signed(fleet.next(by.key, NOW, kind, Object.entries(fields)), by));
  await make(kim, "add-fleet", { id: "paris", name: "Paris", parent: "top" });
  for (const id of ["m1", "m2"]) await make(kim, "add-machine", { id, key: eve.key, into: "paris" });
  await make(kim, "group", { id: "all", name: "IT", permissions: "*,*@any", covers: "fleet:top" });
  await make(kim, "group", { id: "desk", name: "Help desk", permissions: "screen.watch", covers: "fleet:paris" });
  await make(kim, "put", { group: "all", person: ana.key, address: "ana@example.com", from: "-", until: "-" });
  await make(kim, "second-person", { machines: "2", hours: "24" });
  return { fleet, make, kim, ana, eve };
}

test("a proposal says what it comes to", async () => {
  const { fleet, eve } = await company();
  const told = (kind: string, fields: Record<string, string>) =>
    proposalText(fleet, { kind, fields: new Map(Object.entries(fields)) }, (id) => id.toUpperCase());
  expect(told("settings", { id: "paris", settings: "+shell.enabled=true" }).text).toBe("Paris: Terminals on, for 2 machines.");
  expect(told("put", { group: "desk", person: eve.key, address: "eve@example.com", from: "-", until: String(NOW) })).toEqual({
    text: "Put eve@example.com in “Help desk”. This lets eve@example.com watch the screen on 2 machines.",
    limits: { from: null, until: NOW, once: false },
  });
  expect(told("share", { machine: "m1", address: "eve@example.com", permissions: "screen.watch", from: "-", until: "-", once: "1" }).text).toBe(
    "Share M1 with eve@example.com. This lets eve@example.com watch the screen on 1 machine.",
  );
  expect(told("group", { id: "all", name: "IT", permissions: "screen.watch", covers: "machine:m1" }).text).toBe(
    "Change the group “IT”, for M1. This lets 1 person watch the screen on 1 machine.",
  );
  expect(told("move-machine", { id: "m1", into: "paris" }).text).toBe("Move M1 to Paris, whose settings let people do more.");
  expect(told("own", { place: "machine:m1", on: "0", kept: "" }).text).toBe("Let groups from above reach M1, which has only permissions of its own.");
  fleet.fleets.set("paris", { ...fleet.fleets.get("paris")!, own: new Set() });
  expect(told("own", { place: "fleet:paris", on: "1", kept: "all" }).text).toBe("Let IT reach Paris, which has only permissions of its own.");
  expect(told("offer", { person: eve.key, address: "eve@example.com", stays: "" }).text).toBe(
    "Hand Company over to eve@example.com, with 2 machines. Once they take it, kim@example.com can't reach it any more.",
  );
  expect(told("offer", { person: eve.key, address: "eve@example.com", stays: "were" }).text).toEndWith(
    "kim@example.com stays as an administrator, until the new owner says otherwise.",
  );
  expect(told("second-person", { machines: "-", hours: "-" }).text).toContain("One person is enough");
});

test("what the rule is", () => {
  expect(ruleText({ machines: 1, hours: 24 })).toContain("access to any machine, and");
  expect(ruleText({ machines: 10, hours: 24 })).toContain("access to 10 machines or more, and");
  expect(ruleText({ machines: 10, hours: 168 })).toEndWith("go ahead alone after 7 days.");
  expect(ruleText({ machines: 10, hours: 30 })).toEndWith("after 30 hours.");
});

test("who is shown a proposal, and whether a change takes one", async () => {
  const { fleet, make, kim, ana, eve } = await company();
  const looser: [string, string][] = [["id", "paris"], ["settings", "+shell.enabled=true"]];
  expect(fleet.allows(kim.key, "settings", looser, NOW)).toBe("with another");
  expect(fleet.allows(kim.key, "settings", [["id", "paris"], ["settings", "files.enabled=false"]], NOW)).toBe("alone");
  expect(fleet.allows(eve.key, "settings", looser, NOW)).toBeNull();
  await make(kim, "put", { group: "desk", person: eve.key, address: "eve@example.com", from: "-", until: "-" }).catch(({ why }) => expect(why).toBe("second person"));
  await make(kim, "propose", { what: "settings", ...Object.fromEntries(looser) });
  const shown = (who: string, now = NOW) => proposalsFor(fleet, who, now).length;
  expect([shown(kim.key), shown(ana.key), shown(eve.key), shown(ana.key, NOW + 30 * 86_400)]).toEqual([1, 1, 0, 0]);
  expect([addressOf(fleet, kim.key), addressOf(fleet, ana.key)]).toEqual(["kim@example.com", "ana@example.com"]);
});

test("an offer is over after a while", async () => {
  const { fleet, make, kim, ana, eve } = await company();
  expect(offerOf(fleet, NOW)).toBeNull();
  await make(kim, "propose", { what: "offer", person: eve.key, address: "eve@example.com", stays: "" });
  expect(offerOf(fleet, NOW)).toBeNull();
  await make(ana, "agree", { proposal: String(fleet.number) });
  const offer = offerOf(fleet, NOW);
  expect(offer).toMatchObject({ to: eve.key, stays: null });
  expect(offerOf(fleet, fleet.ends(offer!))).toBeNull();
});
