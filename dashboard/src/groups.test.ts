import { beforeAll, describe, expect, test } from "bun:test";

import {
  above,
  comingTo,
  coversText,
  keptOutOf,
  machinesIn,
  machinesOf,
  mostAt,
  ownFields,
  pathOf,
  peopleAt,
  phrases,
  reaching,
  reasons,
  said,
  treeOf,
} from "./groups.js";
import { exportPublicKey, generateSigningKey, sign, toBase64 } from "./security/crypto.js";
import { Fleet, Permissions, createFleet } from "./security/fleet.js";

async function someone() {
  const pair = await generateSigningKey();
  return { key: toBase64(await exportPublicKey(pair.publicKey)), pair };
}

let company: Fleet;
let keys: Record<"kim" | "ana" | "ben" | "lee", string>;

// Company with Paris and Lyon; a machine in each, one in Paris's lab and one
// at the top. National IT has everything, Paris IT is in Paris, and Lee was
// given one machine.
beforeAll(async () => {
  const kim = await someone();
  const [ana, ben, lee, pc] = await Promise.all([someone(), someone(), someone(), someone()]);
  keys = { kim: kim.key, ana: ana.key, ben: ben.key, lee: lee.key };
  const signed = async (statement: string) => ({ statement, signature: toBase64(await sign(kim.pair.privateKey, statement)) });
  company = await Fleet.start(await signed(createFleet("top", kim.key, "kim@example.com", "Company", 10)));
  const change = async (kind: string, fields: Record<string, string>): Promise<void> =>
    company.add(await signed(company.next(kim.key, 10, kind, Object.entries(fields))));
  await change("add-fleet", { id: "paris", name: "Paris", parent: "top" });
  await change("add-fleet", { id: "lyon", name: "Lyon", parent: "top" });
  await change("add-fleet", { id: "lab", name: "Lab", parent: "paris" });
  for (const [id, into] of [["m0", "top"], ["m1", "paris"], ["m2", "lyon"], ["m3", "lab"]]) {
    await change("add-machine", { id: id!, key: pc.key, into: into! });
  }
  const group = (id: string, name: string, permissions: string, covers: string) => change("group", { id, name, permissions, covers });
  const put = (group: string, person: string, address: string, from = "-", until = "-") =>
    change("put", { group, person, address, from, until });
  await group("nat", "National IT", "*,*@any", "fleet:top");
  await group("pit", "Paris IT", "screen.watch,terminal.open@user,health.numbers", "fleet:paris,machine:m2");
  await put("nat", ana.key, "ana@example.com");
  await put("pit", ana.key, "ana@example.com");
  await put("pit", ben.key, "ben@example.com", "-", "100");
  await change("share", {
    id: "s1", machine: "m1", key: pc.key, person: lee.key, address: "lee@example.com",
    permissions: "terminal.open@account:web", from: "50", until: "-", once: "0",
  });
});

describe("fleets inside fleets", () => {
  test("a tree, by name, with how many machines", () => {
    expect(treeOf(company).map(({ name, depth, machines, all }) => [name, depth, machines, all])).toEqual([
      ["Company", 0, 1, 4],
      ["Lyon", 1, 1, 1],
      ["Paris", 1, 1, 2],
      ["Lab", 2, 1, 1],
    ]);
    expect(above(company, "lab")).toEqual(["top", "paris", "lab"]);
    expect(pathOf(company, "lab")).toBe("Company / Paris / Lab");
  });

  test("groups reach what's inside, and say where they come from", () => {
    const at = (place: `fleet:${string}` | `machine:${string}`) => reaching(company, place).map(({ group, from }) => [group.name, from]);
    expect(at("fleet:top")).toEqual([["National IT", null]]);
    expect(at("fleet:paris")).toEqual([["National IT", "top"], ["Paris IT", null]]);
    expect(at("machine:m3")).toEqual([["National IT", "top"], ["Paris IT", "paris"]]);
    expect(at("machine:m2")).toEqual([["National IT", "top"], ["Paris IT", null]]);
    expect(at("machine:gone")).toEqual([]);
    const covers = company.groups.get("pit")!.covers;
    expect(machinesIn(company, "paris").sort()).toEqual(["m1", "m3"]);
    expect(machinesOf(company, "pit", covers).sort()).toEqual(["m1", "m2", "m3"]);
    expect(coversText(company, covers, () => "Reception")).toBe("Paris and Reception");
    expect(coversText(company, covers, () => null)).toBe("Paris and 1 machine");
  });
});

describe("only permissions of its own", () => {
  const closed = (place: `fleet:${string}` | `machine:${string}`, ...kept: string[]) => company.withOwn(place, new Set(kept));

  test("groups from above come to a place, whether they reach it or not", () => {
    const coming = (fleet: Fleet, place: `fleet:${string}` | `machine:${string}`) =>
      comingTo(fleet, place).map(({ group, from }) => [group.name, from]);
    expect(coming(company, "machine:m1")).toEqual([["National IT", "top"], ["Paris IT", "paris"]]);
    expect(coming(closed("machine:m1"), "machine:m1")).toEqual(coming(company, "machine:m1"));
    // Not what covers it itself, nor what's kept out further up.
    expect(coming(company, "machine:m2")).toEqual([["National IT", "top"]]);
    expect(coming(company, "fleet:paris")).toEqual([["National IT", "top"]]);
    expect(coming(closed("fleet:paris"), "machine:m1")).toEqual([["Paris IT", "paris"]]);
    expect(coming(company, "fleet:top")).toEqual([]);
  });

  test("a group doesn't reach it, unless it's kept", () => {
    const [lab, kept] = [closed("fleet:lab"), closed("fleet:lab", "pit")];
    const covers = company.groups.get("pit")!.covers;
    expect(reaching(lab, "machine:m3")).toEqual([]);
    expect(reaching(kept, "machine:m3").map(({ group }) => group.name)).toEqual(["Paris IT"]);
    expect(machinesOf(lab, "pit", covers)).toEqual(["m1", "m2"]);
    expect(machinesIn(lab, "paris").sort()).toEqual(["m1", "m3"]);
    expect(peopleAt(lab, "machine:m3", 20).map(({ address }) => address)).toEqual(["kim@example.com"]);
    expect(reasons(lab, keys.ana, "machine:m3", 20)).toEqual([]);
    expect(keptOutOf(lab, "pit", covers)).toEqual(["fleet:lab"]);
    expect(keptOutOf(kept, "pit", covers)).toEqual([]);
    // One that's new isn't among those kept.
    expect(keptOutOf(kept, null, covers)).toEqual(["fleet:lab"]);
  });

  test("what's signed for it", () => {
    expect(ownFields("machine:m1", null)).toEqual([["place", "machine:m1"], ["on", "0"], ["kept", ""]]);
    expect(ownFields("machine:m1", new Set(["pit", "nat"]))).toEqual([["place", "machine:m1"], ["on", "1"], ["kept", "nat,pit"]]);
  });
});

describe("who may do what", () => {
  test("everyone there now, and through what", () => {
    const at = (now: number) => peopleAt(company, "machine:m1", now).map(({ address, through }) => [address, ...through]);
    expect(at(20)).toEqual([
      ["ana@example.com", "National IT", "Paris IT"],
      ["ben@example.com", "Paris IT"],
      ["kim@example.com", "Owner"],
    ]);
    // Ben's time is over, and Lee's has come.
    expect(at(100).map(([address]) => address)).toEqual(["ana@example.com", "kim@example.com", "lee@example.com"]);
    expect(peopleAt(company, "fleet:lyon", 20).map(({ address }) => address)).toEqual(["ana@example.com", "kim@example.com"]);
  });

  test("what one of them may do, and where each comes from", () => {
    expect(reasons(company, keys.ben, "machine:m1", 20)).toEqual([
      { section: "Screen", labels: ["Watch the screen"], through: ["Paris IT"] },
      { section: "Health", labels: ["Numbers"], through: ["Paris IT"] },
      { section: "As the signed-in user", labels: ["Terminal"], through: ["Paris IT"] },
    ]);
    expect(reasons(company, keys.ben, "machine:m1", 100)).toEqual([]);
    expect(reasons(company, keys.lee, "machine:m1", 100)).toEqual([{ section: "As web", labels: ["Terminal"], through: ["Shared"] }]);
    expect(reasons(company, keys.kim, "machine:m1", 20)).toEqual([{ section: "Everything", labels: [], through: ["Owner"] }]);
    const ana = reasons(company, keys.ana, "machine:m1", 20);
    const screen = ana.filter(({ section }) => section === "Screen");
    expect(screen.map(({ labels, through }) => [labels[0]!, labels.length > 1, ...through])).toEqual([
      ["Watch the screen", false, "National IT", "Paris IT"],
      ["Sound", true, "National IT"],
    ]);
    expect(ana.some(({ section }) => section === "As System")).toBe(false);
    // Moving machines is about fleets, not about one machine.
    const moves = (place: "machine:m1" | "fleet:top") => reasons(company, keys.ana, place, 20).some(({ labels }) => labels.includes("Move machines"));
    expect([moves("machine:m1"), moves("fleet:top")]).toEqual([false, true]);
  });

  test("who may give it is by the list's own rules", () => {
    const may = (permissions: string, covers: "fleet:paris" | "fleet:top", who = keys.ana) =>
      company.gives(who, "access.groups", null, [{ permissions: new Permissions(new Set(permissions.split(","))), covers: new Set([covers]) }], 20, null);
    expect(may("terminal.open@any", "fleet:paris")).toBe(true);
    expect(may("terminal.open@system", "fleet:paris")).toBe(false);
    expect(may("screen.watch", "fleet:paris", keys.ben)).toBe(false);
    // In two places, what they have in both.
    expect(mostAt(company, keys.ben, ["fleet:paris", "machine:m2"], 20).has("screen.watch")).toBe(true);
    expect(mostAt(company, keys.ben, ["fleet:paris", "fleet:lyon"], 20).list()).toEqual([]);
    const both = mostAt(company, keys.ana, ["fleet:paris", "fleet:lyon"], 20);
    expect([both.has("fleets.create"), both.has("terminal.open@any"), both.has("terminal.open@system")]).toEqual([true, true, false]);
  });
});

describe("in words", () => {
  const of = (...all: string[]) => new Permissions(new Set(all));
  test("the most first, and each account once", () => {
    expect(phrases(of("screen.watch", "screen.control", "terminal.open@any", "terminal.open@user", "files.get@account:web"))).toEqual([
      "open a terminal as any account",
      "get files as web",
      "use the mouse and keyboard",
    ]);
    expect(phrases(of("terminal.open@user", "scripts.run@user", "files.send@user", "power.lock"))).toEqual([
      "open a terminal, run scripts and send files as the signed-in user",
      "use the power menu",
    ]);
    expect(phrases(of("*", "*@any", "*@system"))[0]).toBe("open a terminal, run scripts and end processes as System and any account");
  });
  test("before it's signed", () => {
    expect(phrases(of("terminal.open@password", "terminal.open@user"))).toEqual([
      "open a terminal as any account they know the password of and the signed-in user",
    ]);
    expect(said("Ana", of("terminal.open@any"), 14)).toBe("This lets Ana open a terminal as any account on 14 machines.");
    expect(said("Ana", of("screen.watch", "health.numbers"), 1)).toBe("This lets Ana watch the screen and see how it's doing on 1 machine.");
    expect(said("Ana", of(), 2)).toBe("This lets Ana see 2 machines in their list, and no more.");
  });
});
