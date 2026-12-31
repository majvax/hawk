import { expect, test } from "bun:test";

import { fleetNames, groupMachines } from "./machineGroups.js";
import type { Machine } from "./protocol.js";
import type { Fleet } from "./security/fleet.js";

const machine = (name: string, more: Partial<Machine> = {}): Machine =>
  ({ id: name, name, fleet: "top", owner: true, ownerEmail: "you@example.com", tags: [], ...more }) as Machine;

const shown = (groups: ReturnType<typeof groupMachines>): [string, string[]][] =>
  groups.map(({ name, machines }) => [name, machines.map(({ name }) => name)]);

const list = (owner: string, name: string): Fleet =>
  ({
    id: "top",
    owner,
    ownerAddress: "you@example.com",
    fleets: new Map([
      ["top", { name, parent: null }],
      ["paris", { name: "Paris", parent: "top" }],
      ["front", { name: "Front desk", parent: "paris" }],
    ]),
    machines: new Map([
      ["PC", { fleet: "top" }],
      ["Till", { fleet: "front" }],
    ]),
  }) as unknown as Fleet;

test("a fleet goes by its path, and a person's own by whose it is", () => {
  expect([...fleetNames(list("me", "you@example.com"), "me")]).toEqual([
    ["PC", "Your machines"],
    ["Till", "Paris / Front desk"],
  ]);
  expect(fleetNames(list("them", "you@example.com"), "me").get("PC")).toBe("Shared by you@example.com");
  expect([...fleetNames(list("them", "Company"), "me").values()]).toEqual(["Company", "Company / Paris / Front desk"]);
});

test("machines are grouped by fleet, those in none last", () => {
  const machines = [
    machine("Till"),
    machine("New", { fleet: null }),
    machine("PC"),
    machine("Studio", { owner: false, ownerEmail: "sam@example.com" }),
  ];
  const names = new Map([
    ["Till", "Paris"],
    ["PC", "Your machines"],
  ]);
  expect(shown(groupMachines(machines, "fleet", names))).toEqual([
    ["Paris", ["Till"]],
    ["Shared by sam@example.com", ["Studio"]],
    ["Your machines", ["PC"]],
    ["Not added yet", ["New"]],
  ]);
});

test("a machine is under each of its tags, whatever their case", () => {
  const machines = [machine("A", { tags: ["Office", "Windows"] }), machine("B", { tags: ["office"] }), machine("C")];
  expect(shown(groupMachines(machines, "tag", new Map()))).toEqual([
    ["Office", ["A", "B"]],
    ["Windows", ["A"]],
    ["Without a tag", ["C"]],
  ]);
  expect(shown(groupMachines(machines, "none", new Map()))).toEqual([["", ["A", "B", "C"]]]);
  expect(groupMachines([], "none", new Map())).toEqual([]);
});
