import { beforeAll, expect, test } from "bun:test";

import { accessOf, cellOf, finding, peopleOf } from "./accessTable.js";
import { SETS } from "./permissions.js";
import { exportPublicKey, generateSigningKey, sign, toBase64 } from "./security/crypto.js";
import { Fleet, createFleet } from "./security/fleet.js";

async function someone() {
  const pair = await generateSigningKey();
  return { key: toBase64(await exportPublicKey(pair.publicKey)), pair };
}

const everything = (): boolean => true;
const set = (name: string): string => SETS.find((set) => set.name === name)!.permissions.join(",");
const NOW = 1000;

let company: Fleet;
let keys: Record<"kim" | "ana" | "ben" | "lee" | "max", string>;

// Paris in Company, with two machines, and one at the top. Technicians reach
// all of it; Ben was among them, and Max will be. Lee was
// given one machine, and another for a visit.
beforeAll(async () => {
  const kim = await someone();
  const [ana, ben, lee, max, pc] = await Promise.all([someone(), someone(), someone(), someone(), someone()]);
  keys = { kim: kim.key, ana: ana.key, ben: ben.key, lee: lee.key, max: max.key };
  const signed = async (statement: string) => ({ statement, signature: toBase64(await sign(kim.pair.privateKey, statement)) });
  company = await Fleet.start(await signed(createFleet("top", kim.key, "kim@example.com", "Company", 10)));
  const change = async (kind: string, fields: Record<string, string>): Promise<void> =>
    company.add(await signed(company.next(kim.key, 10, kind, Object.entries(fields))));
  await change("add-fleet", { id: "paris", name: "Paris", parent: "top" });
  for (const [id, into] of [["m0", "top"], ["m1", "paris"], ["m2", "paris"]]) await change("add-machine", { id: id!, key: pc.key, into: into! });
  await change("group", { id: "tech", name: "Technicians", permissions: set("Can control"), covers: "fleet:top" });
  const put = (person: string, address: string, from: string, until: string) =>
    change("put", { group: "tech", person, address, from, until });
  await put(ana.key, "ana@example.com", "-", "-");
  await put(ben.key, "ben@example.com", "-", "500");
  await put(max.key, "max@example.com", "9999999999", "-");
  const share = (id: string, machine: string, who: string, address: string, permissions: string, until = "-", once = "0") =>
    change("share", { id, machine, key: pc.key, person: who, address, permissions, from: "-", until, once });
  await share("s1", "m1", lee.key, "lee@example.com", set("Can watch"));
  await share("s2", "m2", lee.key, "lee@example.com", set("Can watch"), "-", "1");
  await share("s3", "m1", ana.key, "ana@example.com", "terminal.open@user");
});

test("everyone with something there, the owner first", () => {
  const who = (id: string, machines: string[], used: string[] = []) => peopleOf(company, id, machines, NOW, used).map(({ address }) => address);
  expect(who("top", ["m0", "m1", "m2"])).toEqual(["kim@example.com", "ana@example.com", "lee@example.com", "max@example.com"]);
  expect(who("top", ["m0"])).toEqual(["kim@example.com", "ana@example.com", "max@example.com"]);
  // That visit is over.
  expect(who("paris", ["m2"], ["s2"])).toEqual(["kim@example.com", "ana@example.com", "max@example.com"]);
});

test("a cell says what they may do, and why", () => {
  const cell = (who: keyof typeof keys, machine: string, used: string[] = []) =>
    cellOf(accessOf(company, keys[who], machine, NOW, used), everything);
  expect(cell("ana", "m0")).toEqual({ text: "Can control", note: "Technicians", later: false });
  // Both together.
  expect(cell("ana", "m1")).toEqual({ text: "Can control +", note: "Technicians", later: false });
  expect(cell("lee", "m1")).toEqual({ text: "Can watch", note: "", later: false });
  expect(cell("lee", "m2")).toEqual({ text: "Can watch", note: "one visit", later: false });
  expect(cell("lee", "m2", ["s2"]).note).toBe("Over");
  expect(cell("lee", "m0")).toEqual({ text: "", note: "", later: false });
  expect(cell("ben", "m0")).toEqual({ text: "", note: "", later: false });
  expect(cell("max", "m0")).toMatchObject({ text: "Can control", later: true });
  expect(cell("max", "m0").note).toStartWith("Technicians from ");
});

test("the share is the one of that machine", () => {
  expect(accessOf(company, keys.lee, "m2", NOW).share).toMatchObject({ id: "s2", machine: "m2", once: true, when: "now" });
  expect(accessOf(company, keys.ana, "m2", NOW).share).toBeNull();
});

test("finding people, or machines", () => {
  const same = (one: string): string => one;
  const find = (text: string) => finding(text, ["ana", "ben"], ["Bench", "Desk"], { person: same, machine: same });
  expect(find("")).toEqual({ people: ["ana", "ben"], machines: ["Bench", "Desk"] });
  expect(find("desk")).toEqual({ people: ["ana", "ben"], machines: ["Desk"] });
  expect(find(" BEN")).toEqual({ people: ["ben"], machines: ["Bench"] });
  expect(find("zoe")).toEqual({ people: [], machines: [] });
});
