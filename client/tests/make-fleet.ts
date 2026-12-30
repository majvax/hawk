// Makes fleet.json: lists of changes, and what comes of them. Held to it are
// client/src/fleet.rs, dashboard/src/security/fleet.ts and
// agent/windows/service/fleet.cpp. What's new (`gains`) and what's in `both`
// is for those that machines run, so not for the dashboard, and who `says` what
// of a proposal is for the other two.
//
//   bun client/tests/make-fleet.ts
//
// What each should come to is written here by hand, never worked out by any of
// them. Only needed when a rule changes: every run makes new keys.
import { writeFileSync } from "node:fs";

import { exportPublicKey, generateSigningKey, sha256, sign, statement, toBase64, utf8 } from "../../dashboard/src/security/crypto.js";

type Fields = Record<string, string>;
interface Signed {
  statement: string;
  signature: string;
}
// Who makes it, what, and with what. `raw` replaces or adds any field, `text`
// changes the whole statement, and `signer` signs in place of `by`.
type Step = [by: string, change: string, fields: Fields, twist?: { raw?: Fields; text?: (text: string) => string; signer?: string; signature?: string }];
interface May {
  who: string;
  place: string;
  time?: number;
  has?: string[];
  lacks?: string[];
}
interface Case {
  name: string;
  new?: boolean;
  steps: Step[];
  refused?: string;
  may?: May[];
  // What the machines of a fleet go by, in order.
  settings?: { fleet: string; are: string }[];
  // What's new on a machine by the last `last` steps: permissions by address.
  gains?: { machine: string; last: number; people?: Record<string, string>; settings?: string }[];
  // What two lists of permissions have in common.
  both?: { one: string; two: string; are: string }[];
  // Whose it is then, and to whom it's held out.
  owner?: string;
  offered?: string;
  // How many machines each enrolment key added.
  keys?: Record<string, number>;
  // The proposals that wait, by which of the steps they are.
  proposals?: number[];
  // Who may agree to one, or drop it, and who may not. When the owner may agree
  // to their own.
  says?: { proposal: number; time?: number; agree?: string[]; drop?: string[]; neither?: string[]; alone?: number }[];
}

const NOW = 1_800_000_000;
const DAY = 86_400;
const HOUR = 3600;

// --- The company ------------------------------------------------------------

const NAMES = ["kim", "nia", "pat", "lou", "tom", "ana", "eve", "machine", "file", "another"] as const;
const keys = new Map<string, { privateKey: CryptoKey; publicKey: string }>();
for (const name of NAMES) {
  const pair = await generateSigningKey();
  keys.set(name, { privateKey: pair.privateKey, publicKey: toBase64(await exportPublicKey(pair.publicKey)) });
}
const key = (name: string): string => keys.get(name)?.publicKey ?? name;
const person = (name: string): Fields => ({ person: key(name), address: `${name}@example.com` });
const put = (group: string, name: string, until = "-", from = "-"): Fields => ({ group, ...person(name), from, until });

const SITE = [
  "screen.watch", "screen.control", "files.get@user", "terminal.open@user", "terminal.open@account:CORP\\helper desk",
  "machines.add", "machines.move", "machines.remove", "fleets.create", "fleets.remove",
  "access.share", "access.people", "access.groups",
].join(",");
const EVERYTHING = "*,*@any";

// Company
// ├── Paris   m1    the group "paris": pat; "both": lou
// │   └── Paris North   m4
// ├── Lyon    m2    "both"
// └── Lille   m3
// "national" has everything but the system account, everywhere: nia.
const BASE: Step[] = [
  ["kim", "create", { name: "Company", address: "kim@example.com" }],
  ["kim", "add-fleet", { id: "paris", name: "Paris", parent: "top" }],
  ["kim", "add-fleet", { id: "lyon", name: "Lyon", parent: "top" }],
  ["kim", "add-fleet", { id: "lille", name: "Lille = the north", parent: "top" }],
  ["kim", "add-fleet", { id: "north", name: "Paris North", parent: "paris" }],
  ["kim", "add-machine", { id: "m1", key: key("machine"), into: "paris" }],
  ["kim", "add-machine", { id: "m2", key: key("machine"), into: "lyon" }],
  ["kim", "add-machine", { id: "m3", key: key("machine"), into: "lille" }],
  ["kim", "add-machine", { id: "m4", key: key("machine"), into: "north" }],
  ["kim", "group", { id: "national", name: "National IT", permissions: EVERYTHING, covers: "fleet:top" }],
  ["kim", "group", { id: "paris-it", name: "Paris IT", permissions: SITE, covers: "fleet:paris" }],
  ["kim", "group", { id: "both", name: "Paris + Lyon IT", permissions: `${SITE},power.restart`, covers: "fleet:paris,fleet:lyon" }],
  ["kim", "put", put("national", "nia")],
  ["kim", "put", put("paris-it", "pat")],
  ["kim", "put", put("both", "lou")],
];

// As a set of them is written.
const sorted = (permissions: string): string => permissions.split(",").sort().join(",");
const group = (id: string, permissions: string, covers: string): Fields => ({ id, name: "A group", permissions, covers });
const share = (id: string, name: string, machine: string, permissions: string, more: Fields = {}): Fields => ({
  id, machine, key: key("machine"), ...person(name), permissions, from: "-", until: "-", once: "0", ...more,
});
const settings = (id: string, all: string): Fields => ({ id, settings: all });
// Pat may change the config of Paris, and Lou loosen it too, there and in Lyon.
const CONFIG: Step[] = [
  ["kim", "group", group("tidy", "config.change,machines.move", "fleet:paris,fleet:lyon")],
  ["kim", "group", group("loose", "config.change,config.loosen,machines.move", "fleet:paris,fleet:lyon")],
  ["kim", "put", put("tidy", "tom")],
  ["kim", "put", put("loose", "ana")],
];
// Who still reaches it from above, by id; null for everyone again.
const own = (place: string, kept: string | null): Fields => ({ place, on: kept === null ? "0" : "1", kept: kept ?? "" });
// Ana may do that in Paris, with all that Pat has.
const LEAD: Step[] = [["kim", "group", group("lead", `${SITE},access.own`, "fleet:paris")], ["kim", "put", put("lead", "ana")]];
const watcher: Step = ["kim", "share", share("s1", "ana", "m1", "screen.watch")];
// Tom may do what Pat does, for a day.
const forADay: Step = ["kim", "put", put("paris-it", "tom", String(NOW + DAY))];

// What gives access to two machines or more takes a second person, or for the
// owner two hours.
const SECOND: Step = ["kim", "second-person", { machines: "2", hours: "2" }];
const propose = (by: string, what: string, fields: Fields, time = NOW): Step => [by, "propose", { what, ...fields }, { raw: { time: String(time) } }];
// About the step with that number, counted from one.
const say = (by: string, change: "agree" | "drop", step: number, time = NOW): Step => [by, change, { proposal: String(BASE.length + step) }, { raw: { time: String(time) } }];
const LOOSER = settings("paris", "+shell.enabled=true");

// To their next owner. `stays` is the group its owner is in after that.
const offer = (name: string, stays = ""): Fields => ({ ...person(name), stays });
const taken = (name: string, time = NOW): Step => [name, "take-over", {}, { raw: { time: String(time) } }];

// What's in a setup file for many machines, and a machine that uses it.
const file = (into: string, more: Fields = {}): Fields => ({ id: "k1", name: "New laptops", key: key("file"), into, machines: "2", until: String(NOW + DAY), ...more });
const joins = (id: string, into: string, time = NOW): Step => ["file", "add-machine", { id, key: key("machine"), into }, { raw: { time: String(time) } }];

const CASES: Case[] = [
  // What people may do.
  {
    name: "the owner may do everything, everywhere",
    steps: [],
    may: [
      { who: "kim", place: "machine:m4", has: ["screen.watch", "terminal.open@system", "terminal.open@any", "terminal.open@account:x", "made.later", "*"] },
      { who: "kim", place: "fleet:lille", has: ["access.groups"] },
    ],
  },
  {
    name: "a group reaches down, and not up or across",
    steps: [],
    may: [
      { who: "pat", place: "machine:m1", has: ["screen.watch", "terminal.open@user"], lacks: ["power.restart", "terminal.open@any", "terminal.open", "*"] },
      { who: "pat", place: "machine:m4", has: ["screen.watch"] },
      { who: "pat", place: "fleet:north", has: ["machines.add"] },
      { who: "pat", place: "machine:m2", lacks: ["screen.watch"] },
      { who: "pat", place: "fleet:top", lacks: ["screen.watch"] },
      { who: "lou", place: "machine:m2", has: ["screen.watch", "power.restart"] },
      { who: "lou", place: "machine:m3", lacks: ["screen.watch"] },
      { who: "eve", place: "machine:m1", lacks: ["screen.watch"] },
      { who: "pat", place: "machine:m9", lacks: ["screen.watch"] },
      { who: "nia", place: "fleet:nowhere", lacks: ["screen.watch"] },
    ],
  },
  {
    name: "any account isn't the system's, and everything includes what's added later",
    steps: [],
    may: [
      {
        who: "nia", place: "machine:m3",
        has: ["made.later", "terminal.open@any", "terminal.open@user", "terminal.open@password", "terminal.open@account:CORP\\kim", "made.later@user"],
        lacks: ["terminal.open@system", "terminal.open@future"],
      },
      { who: "pat", place: "machine:m1", has: ["terminal.open@account:CORP\\helper desk"], lacks: ["terminal.open@account:CORP\\kim", "files.get@account:CORP\\helper desk"] },
    ],
  },
  {
    name: "groups add up, each with its own accounts",
    steps: [
      ["kim", "group", group("g1", "terminal.open@user", "machine:m3")],
      ["kim", "group", group("g2", "scripts.run@system", "fleet:lille")],
      ["kim", "put", put("g1", "ana")],
      ["kim", "put", put("g2", "ana")],
    ],
    may: [{ who: "ana", place: "machine:m3", has: ["terminal.open@user", "scripts.run@system"], lacks: ["terminal.open@system", "scripts.run@user"] }],
  },
  {
    name: "being in a group can start, and end",
    steps: [["kim", "put", put("paris-it", "tom", String(NOW + DAY), String(NOW + 10))]],
    may: [
      { who: "tom", place: "machine:m1", time: NOW + 9, lacks: ["screen.watch"] },
      { who: "tom", place: "machine:m1", time: NOW + 10, has: ["screen.watch"] },
      { who: "tom", place: "machine:m1", time: NOW + DAY - 1, has: ["screen.watch"] },
      { who: "tom", place: "machine:m1", time: NOW + DAY, lacks: ["screen.watch"] },
    ],
  },
  {
    name: "a permission nobody here knows is kept",
    steps: [["kim", "share", share("s1", "ana", "m1", "made.later@somehow:else,made.later")]],
    may: [{ who: "ana", place: "machine:m1", has: ["made.later", "made.later@somehow:else"], lacks: ["made.later@user"] }],
  },

  // Groups.
  {
    name: "a site makes a group of its own, with what it has",
    steps: [["pat", "group", group("g1", "screen.watch,terminal.open@user", "fleet:north,machine:m1")], ["pat", "put", put("g1", "ana")]],
    may: [{ who: "ana", place: "machine:m4", has: ["screen.watch"] }, { who: "ana", place: "machine:m1", has: ["terminal.open@user"], lacks: ["access.people"] }],
  },
  { name: "nobody gives a permission they don't have", steps: [["pat", "group", group("g1", "power.restart", "fleet:paris")]], refused: "not allowed" },
  { name: "nor another account", steps: [["pat", "group", group("g1", "terminal.open@any", "fleet:paris")]], refused: "not allowed" },
  { name: "nor the system's, having any other", steps: [["nia", "group", group("g1", "terminal.open@system", "fleet:paris")]], refused: "not allowed" },
  { name: "nor everything, having all there is now", steps: [["pat", "group", group("g1", "*", "fleet:paris")]], refused: "not allowed" },
  { name: "nor where they have nothing", steps: [["pat", "group", group("g1", "screen.watch", "fleet:paris,fleet:lyon")]], refused: "not allowed" },
  { name: "nor above", steps: [["pat", "group", group("g1", "screen.watch", "fleet:top")]], refused: "not allowed" },
  { name: "a site can't change a group that reaches further", steps: [["pat", "group", { id: "both", name: "Ours", permissions: SITE, covers: "fleet:paris" }]], refused: "not allowed" },
  { name: "nor take away what it doesn't have", steps: [["kim", "group", group("g1", "power.restart", "fleet:paris")], ["pat", "group", group("g1", "screen.watch", "fleet:paris")]], refused: "not allowed" },
  { name: "nor remove such a group", steps: [["pat", "remove-group", { id: "both" }]], refused: "not allowed" },
  { name: "but those over it can", steps: [["nia", "remove-group", { id: "both" }]], may: [{ who: "lou", place: "machine:m2", lacks: ["screen.watch"] }] },
  {
    name: "a changed group keeps its people",
    steps: [["nia", "group", { id: "paris-it", name: "Paris", permissions: "screen.watch", covers: "fleet:lille" }]],
    may: [{ who: "pat", place: "machine:m3", has: ["screen.watch"], lacks: ["screen.control"] }, { who: "pat", place: "machine:m1", lacks: ["screen.watch"] }],
  },
  { name: "changing groups is a permission", steps: [["kim", "group", group("g1", "screen.watch,access.people", "fleet:paris")], ["kim", "put", put("g1", "ana")], ["ana", "group", group("g2", "screen.watch", "fleet:paris")]], refused: "not allowed" },
  { name: "having any part in it is too", steps: [["eve", "group", group("g1", "", "fleet:paris")]], refused: "not allowed" },
  { name: "a group covers something", steps: [["kim", "group", group("g1", "screen.watch", "")]], refused: "unfit" },
  { name: "and something that's there", steps: [["kim", "group", group("g1", "screen.watch", "machine:m9")]], refused: "unfit" },
  { name: "a group that isn't there can't be removed", steps: [["kim", "remove-group", { id: "g9" }]], refused: "unfit" },

  // People.
  { name: "putting people in needs all that it gives", steps: [["pat", "put", put("both", "ana")]], refused: "not allowed" },
  { name: "with it, that's enough", steps: [["pat", "put", put("paris-it", "ana")]], may: [{ who: "ana", place: "machine:m1", has: ["screen.control"] }] },
  { name: "taking them out does as well", steps: [["pat", "take", { group: "both", person: key("lou") }]], refused: "not allowed" },
  { name: "someone taken out is out", steps: [["nia", "take", { group: "paris-it", person: key("pat") }]], may: [{ who: "pat", place: "machine:m1", lacks: ["screen.watch"] }] },
  {
    name: "what they changed before stays, and nothing new is taken",
    steps: [["pat", "put", put("paris-it", "ana")], ["nia", "take", { group: "paris-it", person: key("pat") }], ["pat", "put", put("paris-it", "eve")]],
    refused: "not allowed",
    may: [{ who: "ana", place: "machine:m1", has: ["screen.watch"] }, { who: "eve", place: "machine:m1", lacks: ["screen.watch"] }],
  },
  { name: "someone who isn't in it can't be taken out", steps: [["kim", "take", { group: "paris-it", person: key("eve") }]], refused: "unfit" },
  { name: "nor be put in a group that isn't there", steps: [["kim", "put", put("g9", "eve")]], refused: "unfit" },
  { name: "taking the owner out of a group leaves them the owner", steps: [["kim", "put", put("paris-it", "kim")], ["pat", "take", { group: "paris-it", person: key("kim") }]], may: [{ who: "kim", place: "machine:m1", has: ["*"] }] },

  // Access that ends.
  { name: "someone there for a day can't let anyone in for longer", steps: [forADay, ["tom", "put", put("paris-it", "eve")]], refused: "not allowed" },
  { name: "nor by a second", steps: [forADay, ["tom", "put", put("paris-it", "eve", String(NOW + DAY + 1))]], refused: "not allowed" },
  { name: "nor share for longer", steps: [forADay, ["tom", "share", share("s1", "eve", "m1", "screen.watch")]], refused: "not allowed" },
  { name: "nor change groups, which don't end", steps: [forADay, ["tom", "group", group("g1", "screen.watch", "fleet:paris")]], refused: "not allowed" },
  { name: "for as long as they are, they can", steps: [forADay, ["tom", "put", put("paris-it", "eve", String(NOW + DAY))]], may: [{ who: "eve", place: "machine:m1", has: ["screen.watch"] }] },
  { name: "and take away what doesn't end", steps: [forADay, ["tom", "take", { group: "paris-it", person: key("pat") }]], may: [{ who: "pat", place: "machine:m1", lacks: ["screen.watch"] }] },
  { name: "after it they can do nothing", steps: [forADay, ["tom", "add-fleet", { id: "f9", name: "Late", parent: "paris" }, { raw: { time: String(NOW + DAY) } }]], refused: "not allowed" },
  { name: "nor say it's earlier than the change before", steps: [forADay, ["kim", "add-fleet", { id: "f8", name: "A", parent: "top" }, { raw: { time: String(NOW + DAY) } }], ["tom", "add-fleet", { id: "f9", name: "B", parent: "paris" }]], refused: "order" },

  // Shares.
  { name: "a share is one person's, on one machine", steps: [watcher], may: [{ who: "ana", place: "machine:m1", has: ["screen.watch"], lacks: ["screen.control"] }, { who: "ana", place: "machine:m4", lacks: ["screen.watch"] }, { who: "ana", place: "fleet:paris", lacks: ["screen.watch"] }] },
  { name: "with at most what they have themselves", steps: [["pat", "share", share("s1", "ana", "m1", "screen.watch,power.restart")]], refused: "not allowed" },
  { name: "and only where", steps: [["pat", "share", share("s1", "ana", "m2", "screen.watch")]], refused: "not allowed" },
  { name: "it's shared again with other terms", steps: [watcher, ["pat", "share", share("s1", "ana", "m1", "screen.control", { until: String(NOW + 60), once: "1" })]], may: [{ who: "ana", place: "machine:m1", has: ["screen.control"], lacks: ["screen.watch"] }, { who: "ana", place: "machine:m1", time: NOW + 60, lacks: ["screen.control"] }] },
  { name: "not by someone who has less than it gave", steps: [["kim", "share", share("s1", "ana", "m1", "power.restart")], ["pat", "share", share("s1", "ana", "m1", "screen.watch")]], refused: "not allowed" },
  { name: "and taken back", steps: [watcher, ["pat", "remove-group", { id: "s1" }]], may: [{ who: "ana", place: "machine:m1", lacks: ["screen.watch"] }] },
  { name: "nobody else is put in it", steps: [watcher, ["kim", "put", put("s1", "eve")]], refused: "unfit" },
  { name: "nor is it made a group", steps: [watcher, ["kim", "group", group("s1", "screen.watch", "machine:m1")]], refused: "unfit" },
  { name: "nor a group a share", steps: [["kim", "share", share("paris-it", "ana", "m1", "screen.watch")]], refused: "unfit" },
  {
    name: "sharing isn't changing groups",
    steps: [["kim", "share", share("s1", "ana", "m1", "screen.watch,access.share")], ["kim", "group", group("g1", "screen.watch", "machine:m1")], ["ana", "remove-group", { id: "g1" }]],
    refused: "not allowed",
  },
  {
    name: "nor the other way round",
    steps: [["kim", "share", share("s1", "ana", "m1", "screen.watch,access.groups")], ["kim", "share", share("s2", "eve", "m1", "screen.watch")], ["ana", "remove-group", { id: "s2" }]],
    refused: "not allowed",
  },
  { name: "sharing a machine that isn't there", steps: [["kim", "share", share("s1", "ana", "m9", "screen.watch")]], refused: "unfit" },
  { name: "sharing it as if it had another key", steps: [["kim", "share", share("s1", "ana", "m1", "screen.watch", { key: key("eve") })]], refused: "unfit" },
  { name: "once is yes or no", steps: [["kim", "share", share("s1", "ana", "m1", "screen.watch", { once: "2" })]], refused: "malformed" },

  // Fleets.
  { name: "a site makes fleets inside its own", steps: [["pat", "add-fleet", { id: "south", name: "Paris South", parent: "north" }]], may: [{ who: "pat", place: "fleet:south", has: ["machines.add"] }, { who: "nia", place: "fleet:south", has: ["machines.add"] }, { who: "lou", place: "fleet:south", has: ["machines.add"] }] },
  { name: "and not beside it", steps: [["pat", "add-fleet", { id: "nice", name: "Nice", parent: "top" }]], refused: "not allowed" },
  { name: "twice the same fleet", steps: [["kim", "add-fleet", { id: "paris", name: "Paris", parent: "lyon" }]], refused: "unfit" },
  { name: "a fleet in one that isn't there", steps: [["kim", "add-fleet", { id: "f9", name: "Lost", parent: "f8" }]], refused: "unfit" },
  { name: "renaming takes the fleet above", steps: [["pat", "rename-fleet", { id: "north", name: "Nord" }]] },
  { name: "which a site hasn't for itself", steps: [["pat", "rename-fleet", { id: "paris", name: "HQ" }]], refused: "not allowed" },
  { name: "the top one can be renamed", steps: [["nia", "rename-fleet", { id: "top", name: "The company" }]] },
  { name: "a fleet with machines stays", steps: [["kim", "remove-fleet", { id: "north" }]], refused: "unfit" },
  { name: "removing one is a permission as well", steps: [["kim", "add-fleet", { id: "nice", name: "Nice", parent: "top" }], ["pat", "remove-fleet", { id: "nice" }]], refused: "not allowed" },
  { name: "or with fleets", steps: [["kim", "move-machine", { id: "m1", into: "lyon" }], ["kim", "remove-fleet", { id: "paris" }]], refused: "unfit" },
  { name: "as does the top one", steps: [["kim", "create", { name: "Again", address: "kim@example.com" }]], refused: "unfit" },
  {
    name: "an empty one goes, and groups that covered only it",
    steps: [
      ["kim", "group", group("g1", "screen.watch", "fleet:north")],
      ["kim", "group", group("g2", "screen.watch", "fleet:north,fleet:lille")],
      ["kim", "put", put("g2", "ana")],
      ["pat", "remove-machine", { id: "m4" }],
      ["pat", "remove-fleet", { id: "north" }],
      ["kim", "add-fleet", { id: "north", name: "Another", parent: "top" }],
      ["kim", "add-machine", { id: "m4", key: key("machine"), into: "north" }],
      ["kim", "put", put("g1", "ana")],
    ],
    refused: "unfit",
    may: [{ who: "ana", place: "machine:m4", lacks: ["screen.watch"] }, { who: "ana", place: "machine:m3", has: ["screen.watch"] }],
  },

  // Machines.
  { name: "a machine has its fleet's permissions at once", steps: [["pat", "add-machine", { id: "m5", key: key("machine"), into: "north" }]], may: [{ who: "pat", place: "machine:m5", has: ["screen.watch"] }, { who: "lou", place: "machine:m5", has: ["screen.watch"] }] },
  { name: "it's added where they may", steps: [["pat", "add-machine", { id: "m5", key: key("machine"), into: "lille" }]], refused: "not allowed" },
  { name: "and once", steps: [["kim", "add-machine", { id: "m1", key: key("machine"), into: "lille" }]], refused: "unfit" },
  { name: "moving one takes it on both sides", steps: [["pat", "move-machine", { id: "m1", into: "lille" }]], refused: "not allowed" },
  { name: "from where it was too", steps: [["lou", "move-machine", { id: "m3", into: "lyon" }]], refused: "not allowed" },
  { name: "with it on both, and all that others get by it, it moves", steps: [["lou", "move-machine", { id: "m2", into: "north" }]], may: [{ who: "pat", place: "machine:m2", has: ["screen.watch"] }] },
  {
    name: "but not to give others more than the mover has",
    steps: [["kim", "group", group("g1", "power.shutdown", "fleet:lyon")], ["lou", "move-machine", { id: "m1", into: "lyon" }]],
    refused: "not allowed",
  },
  {
    name: "those who had it before the move don't count",
    steps: [["kim", "group", group("g1", "power.shutdown", "fleet:lyon,fleet:paris")], ["lou", "move-machine", { id: "m1", into: "lyon" }]],
    may: [{ who: "pat", place: "machine:m1", lacks: ["screen.watch"] }],
  },
  { name: "a move to where it is", steps: [["kim", "move-machine", { id: "m1", into: "paris" }]], refused: "unfit" },
  { name: "or nowhere", steps: [["kim", "move-machine", { id: "m1", into: "f9" }]], refused: "unfit" },
  { name: "a machine that's removed takes its shares along", steps: [watcher, ["pat", "remove-machine", { id: "m1" }], ["pat", "add-machine", { id: "m1", key: key("machine"), into: "paris" }]], may: [{ who: "ana", place: "machine:m1", lacks: ["screen.watch"] }, { who: "pat", place: "machine:m1", has: ["screen.watch"] }] },
  { name: "removing one is a permission", steps: [["pat", "remove-machine", { id: "m2" }]], refused: "not allowed" },

  // The list itself.
  { name: "a change by someone else's key", steps: [["kim", "remove-machine", { id: "m1" }, { signer: "eve" }]], refused: "signature" },
  { name: "a signature that's none", steps: [["kim", "remove-machine", { id: "m1" }, { signature: "AAAA" }]], refused: "signature" },
  { name: "a change after another list's", steps: [["kim", "remove-machine", { id: "m1" }, { raw: { previous: toBase64(await sha256(utf8("another"))) } }]], refused: "order" },
  { name: "a number left out", steps: [["kim", "remove-machine", { id: "m1" }, { raw: { number: "17" } }]], refused: "order" },
  { name: "another fleet's change", steps: [["kim", "remove-machine", { id: "m1" }, { raw: { fleet: "other" } }]], refused: "order" },
  { name: "a change this Hawk doesn't know", steps: [["kim", "teleport", { id: "m1" }]], refused: "unknown" },
  { name: "a field too many", steps: [["kim", "remove-machine", { id: "m1", unless: "raining" }]], refused: "malformed" },
  { name: "a field missing", steps: [["kim", "add-machine", { id: "m5", key: key("machine") }]], refused: "malformed" },
  { name: "a field under another name", steps: [["kim", "group", { id: "g1", name: "A", permission: "screen.watch", covers: "fleet:top" }]], refused: "malformed" },
  { name: "a field twice", steps: [["kim", "remove-machine", { id: "m1" }, { text: (text) => `${text}\nid=m2` }]], refused: "malformed" },
  { name: "a line that isn't one", steps: [["kim", "remove-machine", { id: "m1" }, { text: (text) => `${text}\n` }]], refused: "malformed" },
  { name: "another kind of statement", steps: [["kim", "remove-machine", { id: "m1" }, { text: (text) => text.replace("hawk-fleet-v1", "hawk-fleet-v2") }]], refused: "malformed" },
  ...["016", "+16", " 16", "16.0", "0x10", "1e1", "", "-1", "1000000000000000"].map((number): Case => ({
    name: `the number written ${JSON.stringify(number)}`, steps: [["kim", "remove-machine", { id: "m1" }, { raw: { number } }]], refused: "malformed",
  })),
  ...["", "a b", "é", "a".repeat(65), "a/b"].map((id): Case => ({
    name: `an id like ${JSON.stringify(id.slice(0, 9))}`, steps: [["kim", "add-fleet", { id, name: "A", parent: "top" }]], refused: "malformed",
  })),
  ...["", "a\tb", "a\u007f", "é".repeat(101)].map((name): Case => ({
    name: `a name like ${JSON.stringify(name.slice(0, 9))}`, steps: [["kim", "add-fleet", { id: "f9", name, parent: "top" }]], refused: "malformed",
  })),
  { name: "a name as long as they get", steps: [["kim", "add-fleet", { id: "f9", name: "é".repeat(100), parent: "top" }]] },
  ...["Screen.watch", "screen.", ".watch", "screen watch", "screen.watch,", ",", "terminal.open@", "terminal.open@account:", "terminal.open@Any", "terminal.open@:x", "**", "*.watch", "screen.watch1", "@user", `a@account:${"x".repeat(300)}`].map((permissions): Case => ({
    name: `permissions like ${JSON.stringify(permissions.slice(0, 24))}`, steps: [["kim", "group", group("g1", permissions, "fleet:top")]], refused: "malformed",
  })),
  ...["top", "fleet:", "group:both", "fleet:top,", "fleet:top;fleet:lyon", "Fleet:top"].map((covers): Case => ({
    name: `covering ${JSON.stringify(covers)}`, steps: [["kim", "group", group("g1", "screen.watch", covers)]], refused: "malformed",
  })),
  ...([
    ["with a space", `${key("ana")} `],
    ["without its end", key("ana").replace(/=+$/, "")],
    // The last letter's spare bits set: another way to write the same key.
    ["written another way", key("ana").replace(/(.)=$/, (_, last: string) => `${String.fromCharCode(last.charCodeAt(0) + 1)}=`)],
    ["that's too short", toBase64(new Uint8Array(33).fill(4))],
    ["of another form", toBase64(new Uint8Array(65).fill(5))],
  ] as [string, string][]).map(([what, text]): Case => ({
    name: `a key ${what}`, steps: [["kim", "put", { ...put("paris-it", "ana"), person: text }]], refused: "malformed",
  })),
  { name: "a change that's too long", steps: [["kim", "group", { ...group("g1", Array(6000).fill("screen.watch").join(","), "fleet:top") }]], refused: "malformed" },

  // What a fleet says of its machines' settings.
  {
    name: "a fleet's settings hold for those inside, where they don't say otherwise",
    steps: [
      ["kim", "settings", settings("top", "+shell.enabled=true,stream.quality=high,shell.keep_minutes=60")],
      ["kim", "settings", settings("paris", "shell.enabled=false,stream.quality=low")],
      ["kim", "settings", settings("north", "+shell.enabled=true,made_later.x=1")],
    ],
    settings: [
      { fleet: "top", are: "+shell.enabled=true,shell.keep_minutes=60,stream.quality=high" },
      { fleet: "lyon", are: "+shell.enabled=true,shell.keep_minutes=60,stream.quality=high" },
      { fleet: "paris", are: "shell.enabled=false,shell.keep_minutes=60,stream.quality=low" },
      { fleet: "north", are: "made_later.x=1,+shell.enabled=true,shell.keep_minutes=60,stream.quality=low" },
      { fleet: "nowhere", are: "" },
    ],
  },
  {
    name: "a fleet's settings are replaced as a whole",
    steps: [["kim", "settings", settings("top", "+shell.enabled=true,files.enabled=false")], ["kim", "settings", settings("top", "stream.quality=low")], ["kim", "settings", settings("lyon", "")]],
    settings: [{ fleet: "lyon", are: "stream.quality=low" }],
  },
  {
    name: "a new name for a fleet leaves its settings",
    steps: [["kim", "settings", settings("paris", "stream.quality=low")], ["kim", "rename-fleet", { id: "paris", name: "Paris 2" }]],
    settings: [{ fleet: "paris", are: "stream.quality=low" }],
  },
  {
    name: "changing settings and loosening them are two permissions",
    steps: [
      ...CONFIG,
      ["tom", "settings", settings("paris", "shell.enabled=false,stream.quality=low")],
      ["ana", "settings", settings("paris", "+shell.enabled=true,stream.quality=low")],
      // What was loosened stays so when somebody changes something else, and
      // can be taken back by them.
      ["tom", "settings", settings("paris", "+shell.enabled=true,stream.quality=high")],
      ["tom", "settings", settings("paris", "stream.quality=high")],
    ],
    settings: [{ fleet: "north", are: "stream.quality=high" }],
  },
  { name: "settings by someone who may only watch", steps: [["pat", "settings", settings("paris", "stream.quality=low")]], refused: "not allowed" },
  { name: "settings of the fleet above", steps: [...CONFIG, ["ana", "settings", settings("top", "stream.quality=low")]], refused: "not allowed" },
  { name: "loosening without that permission", steps: [...CONFIG, ["tom", "settings", settings("paris", "+shell.enabled=true")]], refused: "not allowed" },
  { name: "loosening further without that permission", steps: [...CONFIG, ["ana", "settings", settings("paris", "+clipboard.mode=pull")], ["tom", "settings", settings("paris", "+clipboard.mode=sync")]], refused: "not allowed" },
  { name: "saying of a setting that it loosens", steps: [...CONFIG, ["tom", "settings", settings("paris", "clipboard.mode=sync")], ["tom", "settings", settings("paris", "+clipboard.mode=sync")]], refused: "not allowed" },
  { name: "dropping what may hold someone back", steps: [...CONFIG, ["tom", "settings", settings("paris", "shell.enabled=false,stream.quality=low")], ["tom", "settings", settings("paris", "stream.quality=low")]], refused: "not allowed" },
  {
    name: "moving a machine to where more is allowed takes loosening it",
    steps: [...CONFIG, ["kim", "settings", settings("lyon", "+shell.enabled=true")], ["ana", "move-machine", { id: "m1", into: "lyon" }]],
    may: [{ who: "lou", place: "machine:m1", has: ["power.restart"] }, { who: "pat", place: "machine:m1", lacks: ["screen.watch"] }],
  },
  { name: "moving a machine to where more is allowed, without", steps: [...CONFIG, ["kim", "settings", settings("lyon", "+shell.enabled=true")], ["tom", "move-machine", { id: "m1", into: "lyon" }]], refused: "not allowed" },
  { name: "moving a machine from where something is held back, without", steps: [...CONFIG, ["kim", "settings", settings("paris", "shell.enabled=false")], ["tom", "move-machine", { id: "m1", into: "lyon" }]], refused: "not allowed" },
  { name: "settings of a fleet that isn't there", steps: [["kim", "settings", settings("nowhere", "stream.quality=low")]], refused: "unfit" },
  { name: "settings with something more", steps: [["kim", "settings", { ...settings("top", ""), note: "x" }]], refused: "malformed" },
  ...([
    ["twice", "stream.quality=low,stream.quality=high"],
    ["twice the same", "stream.quality=low,stream.quality=low"],
    ["both ways", "+shell.enabled=true,shell.enabled=true"],
    ["without a table", "quality=low"],
    ["with two tables", "a.b.c=low"],
    ["without a value", "stream.quality="],
    ["without one at all", "stream.quality"],
    ["with two", "stream.quality=low=high"],
    ["with a space", "stream.quality=low, shell.enabled=false"],
    ["that ends too early", "stream.quality=low,"],
    ["in capitals", "stream.quality=LOW"],
    ["that's too long", `stream.quality=${"x".repeat(41)}`],
    ["with two signs", "++shell.enabled=true"],
  ] as [string, string][]).map(([what, text]): Case => ({
    name: `a setting ${what}`, steps: [["kim", "settings", settings("top", text)]], refused: "malformed",
  })),

  // What a machine may wait with: only what lets somebody do more there.
  { name: "someone put in a group gains it where that reaches", steps: [["kim", "put", put("paris-it", "tom")]], gains: [
    { machine: "m1", last: 1, people: { "tom@example.com": sorted(SITE) } },
    { machine: "m4", last: 1, people: { "tom@example.com": sorted(SITE) } },
    { machine: "m2", last: 1 },
    { machine: "m9", last: 1 },
  ] },
  { name: "what they had some other way isn't new", steps: [["kim", "put", put("paris-it", "lou")], ["kim", "put", put("both", "pat")]], gains: [
    { machine: "m1", last: 2, people: { "pat@example.com": "power.restart" } },
    { machine: "m1", last: 1, people: { "pat@example.com": "power.restart" } },
    { machine: "m2", last: 2, people: { "pat@example.com": sorted(`${SITE},power.restart`) } },
  ] },
  { name: "nor is what the owner is given", steps: [["kim", "put", put("paris-it", "kim")]], gains: [{ machine: "m1", last: 1 }] },
  { name: "taking away gives nothing, and giving back does", steps: [["kim", "take", { group: "paris-it", person: key("pat") }], ["kim", "put", put("paris-it", "pat")]], gains: [
    { machine: "m1", last: 1, people: { "pat@example.com": sorted(SITE) } },
    { machine: "m1", last: 2 },
  ] },
  { name: "a group that may do more, for some it's new", steps: [["kim", "group", group("paris-it", `${SITE},power.restart,terminal.open@any`, "fleet:paris")]], gains: [
    { machine: "m1", last: 1, people: { "pat@example.com": "power.restart,terminal.open@any" } },
  ] },
  { name: "a name is only a name", steps: [["kim", "rename-fleet", { id: "paris", name: "Paris 2" }], ["kim", "group", { id: "paris-it", name: "P", permissions: SITE, covers: "fleet:paris" }]], gains: [{ machine: "m1", last: 2 }] },
  { name: "for longer is new, and for less isn't", steps: [forADay, ["kim", "put", put("paris-it", "tom", String(NOW + 2 * DAY))], ["kim", "put", put("paris-it", "tom", String(NOW + 9), String(NOW + 5))]], gains: [
    { machine: "m1", last: 3, people: { "tom@example.com": sorted(SITE) } },
    { machine: "m1", last: 2 },
    { machine: "m1", last: 1 },
  ] },
  { name: "from earlier is new", steps: [["kim", "put", put("paris-it", "tom", "-", String(NOW + 9))], ["kim", "put", put("paris-it", "tom")]], gains: [
    { machine: "m1", last: 1, people: { "tom@example.com": sorted(SITE) } },
  ] },
  { name: "one more visit is new", steps: [["kim", "share", share("s1", "ana", "m1", "screen.watch", { once: "1" })], ["kim", "share", share("s1", "ana", "m1", "screen.watch", { once: "1" })]], gains: [
    { machine: "m1", last: 1, people: { "ana@example.com": "screen.watch" } },
  ] },
  { name: "to last after a visit too", steps: [["kim", "share", share("s1", "ana", "m1", "screen.watch", { once: "1" })], ["kim", "share", share("s1", "ana", "m1", "screen.watch")]], gains: [
    { machine: "m1", last: 1, people: { "ana@example.com": "screen.watch" } },
  ] },
  { name: "a visit for whoever may anyway isn't", steps: [watcher, ["kim", "share", share("s2", "ana", "m1", "screen.watch", { once: "1" })]], gains: [{ machine: "m1", last: 1 }] },
  { name: "a machine that moves meets others", steps: [["kim", "move-machine", { id: "m3", into: "paris" }]], gains: [
    { machine: "m3", last: 1, people: { "pat@example.com": sorted(SITE), "lou@example.com": sorted(`${SITE},power.restart`) } },
    { machine: "m1", last: 1 },
  ] },
  { name: "taken out and put back in, all of it is new", steps: [["kim", "remove-machine", { id: "m3" }], ["kim", "add-machine", { id: "m3", key: key("machine"), into: "lille" }]], gains: [
    { machine: "m3", last: 1, people: { "nia@example.com": EVERYTHING } },
  ] },
  { name: "settings that let people do more are new, others aren't", steps: [["kim", "settings", settings("top", "+shell.enabled=true,stream.quality=low")], ["kim", "settings", settings("paris", "shell.enabled=false,+files.enabled=true")]], gains: [
    { machine: "m1", last: 2, settings: "+files.enabled=true" },
    { machine: "m2", last: 2, settings: "+shell.enabled=true" },
    { machine: "m2", last: 1 },
  ] },
  { name: "nor is the end of one", steps: [["kim", "settings", settings("paris", "shell.enabled=false")], ["kim", "settings", settings("paris", "")]], gains: [{ machine: "m1", last: 1 }] },
  { name: "unless what's further up says it then", steps: [["kim", "settings", settings("top", "+shell.enabled=true")], ["kim", "settings", settings("paris", "shell.enabled=false")], ["kim", "settings", settings("paris", "")]], gains: [
    { machine: "m1", last: 1, settings: "+shell.enabled=true" },
  ] },
  { name: "what two lists have in common", steps: [], both: [
    { one: "screen.watch,power.restart", two: "screen.watch,files.send@user", are: "screen.watch" },
    { one: "*", two: "screen.watch,terminal.open@user", are: "screen.watch" },
    { one: "*,*@any", two: "screen.watch,terminal.open@user,terminal.open@system", are: "screen.watch,terminal.open@user" },
    { one: "terminal.open@any", two: "terminal.open@account:CORP\\kim,files.get@user", are: "terminal.open@account:CORP\\kim" },
    { one: "terminal.open@any", two: "*@user", are: "terminal.open@user" },
    { one: "terminal.open@any", two: "terminal.open@system", are: "" },
    { one: "terminal.open@user", two: "terminal.open", are: "" },
    { one: "", two: "*,*@any", are: "" },
  ] },

  // A second person.
  { name: "without the rule, one is enough", steps: [["kim", "settings", LOOSER], ["pat", "put", put("paris-it", "eve")]], settings: [{ fleet: "paris", are: "+shell.enabled=true" }] },
  { name: "without the rule, nothing is proposed", steps: [propose("kim", "settings", LOOSER)], refused: "unfit" },
  { name: "with it, one person doesn't loosen settings", steps: [SECOND, ["kim", "settings", LOOSER]], refused: "second person" },
  { name: "however few machines it's for", steps: [["kim", "second-person", { machines: "500", hours: "1" }], ["nia", "settings", settings("lille", "+files.enabled=true")]], refused: "second person" },
  { name: "nor by taking away what held them back", steps: [["kim", "settings", settings("paris", "shell.enabled=false")], SECOND, ["kim", "settings", settings("paris", "")]], refused: "second person" },
  { name: "nor by moving a machine to where they're looser", steps: [["kim", "settings", settings("lyon", "+shell.enabled=true")], SECOND, ["kim", "move-machine", { id: "m1", into: "lyon" }]], refused: "second person" },
  { name: "stricter takes nobody else", steps: [SECOND, ["kim", "settings", settings("paris", "shell.enabled=false")]], settings: [{ fleet: "paris", are: "shell.enabled=false" }] },
  { name: "whoever may not do it hears that first", steps: [SECOND, ["pat", "settings", LOOSER]], refused: "not allowed" },
  {
    name: "somebody else who may agrees, and it's done",
    steps: [SECOND, propose("kim", "settings", LOOSER), say("nia", "agree", 2)],
    settings: [{ fleet: "north", are: "+shell.enabled=true" }],
    gains: [{ machine: "m4", last: 1, settings: "+shell.enabled=true" }],
    proposals: [],
  },
  { name: "until then nothing is different", steps: [SECOND, propose("kim", "settings", LOOSER)], settings: [{ fleet: "north", are: "" }], gains: [{ machine: "m4", last: 1 }], proposals: [2] },
  { name: "the owner agrees at once to somebody else's", steps: [SECOND, propose("nia", "settings", LOOSER), say("kim", "agree", 2)], settings: [{ fleet: "paris", are: "+shell.enabled=true" }], proposals: [] },
  { name: "nobody agrees to their own", steps: [SECOND, propose("nia", "settings", LOOSER), say("nia", "agree", 2, NOW + 2 * HOUR)], refused: "not allowed" },
  { name: "nor somebody who couldn't do it themselves", steps: [SECOND, propose("kim", "settings", LOOSER), say("pat", "agree", 2)], refused: "not allowed" },
  { name: "the owner doesn't before the wait is over", steps: [SECOND, propose("kim", "settings", LOOSER), say("kim", "agree", 2, NOW + 2 * HOUR - 1)], refused: "not allowed" },
  { name: "and does once it is", steps: [SECOND, propose("kim", "settings", LOOSER), say("kim", "agree", 2, NOW + 2 * HOUR)], settings: [{ fleet: "paris", are: "+shell.enabled=true" }], proposals: [] },
  {
    name: "who has a say in it",
    steps: [SECOND, propose("kim", "settings", LOOSER), propose("nia", "put", put("paris-it", "eve"))],
    says: [
      { proposal: 2, agree: ["nia"], drop: ["nia", "kim"], neither: ["pat", "eve"], alone: NOW + 2 * HOUR },
      { proposal: 2, time: NOW + 2 * HOUR, agree: ["nia", "kim"] },
      { proposal: 3, agree: ["kim", "pat", "lou"], drop: ["kim", "pat", "nia"], neither: ["eve"] },
      { proposal: 3, time: NOW + 2 * HOUR, agree: ["kim", "pat"] },
      { proposal: 4, neither: ["kim", "nia"] },
    ],
    proposals: [2, 3],
  },
  { name: "a proposal lasts thirty days", steps: [SECOND, propose("kim", "settings", LOOSER), say("nia", "agree", 2, NOW + 30 * DAY)], refused: "unfit" },
  { name: "and until then", steps: [SECOND, propose("kim", "settings", LOOSER), say("nia", "agree", 2, NOW + 30 * DAY - 1)], proposals: [] },
  { name: "it's agreed to once", steps: [SECOND, propose("kim", "settings", LOOSER), say("nia", "agree", 2), say("nia", "agree", 2)], refused: "unfit" },
  { name: "one that isn't there", steps: [SECOND, say("nia", "agree", 9)], refused: "unfit" },
  { name: "one that isn't a number", steps: [SECOND, ["nia", "agree", { proposal: "first" }]], refused: "malformed" },
  { name: "whoever proposed it left before it's agreed to", steps: [SECOND, propose("nia", "settings", LOOSER), ["kim", "take", { group: "national", person: key("nia") }], say("kim", "agree", 2)], refused: "not allowed" },
  { name: "nobody proposes what they may not", steps: [SECOND, propose("pat", "settings", LOOSER)], refused: "not allowed" },
  { name: "nor what takes nobody else", steps: [SECOND, propose("kim", "settings", settings("paris", "shell.enabled=false"))], refused: "unfit" },
  { name: "nor what no Hawk knows", steps: [SECOND, propose("kim", "make-coffee", {})], refused: "unknown" },
  { name: "nor a proposal", steps: [SECOND, propose("kim", "propose", {})], refused: "unfit" },
  { name: "nor with something missing", steps: [SECOND, propose("kim", "settings", { id: "paris" })], refused: "malformed" },
  { name: "nor with something more", steps: [SECOND, propose("kim", "settings", { ...LOOSER, more: "1" })], refused: "malformed" },

  // What's large.
  { name: "putting someone in where two machines are", steps: [SECOND, ["pat", "put", put("paris-it", "eve")]], refused: "second person" },
  { name: "both could have done it", steps: [SECOND, propose("pat", "put", put("paris-it", "eve")), say("nia", "agree", 2)], may: [{ who: "eve", place: "machine:m4", has: ["screen.watch"] }] },
  { name: "nobody agrees to more than they have", steps: [SECOND, propose("kim", "put", put("both", "eve")), say("pat", "agree", 2)], refused: "not allowed" },
  { name: "nor for longer", steps: [forADay, SECOND, propose("kim", "put", put("paris-it", "eve")), say("tom", "agree", 3)], refused: "not allowed" },
  { name: "one machine isn't many", steps: [["kim", "group", group("g1", "screen.watch", "fleet:lille")], SECOND, ["kim", "put", put("g1", "eve")], ["kim", "share", share("s1", "eve", "m1", "screen.watch")]], may: [{ who: "eve", place: "machine:m3", has: ["screen.watch"] }, { who: "eve", place: "machine:m1", has: ["screen.watch"] }] },
  { name: "unless the rule says so", steps: [["kim", "second-person", { machines: "1", hours: "2" }], ["kim", "share", share("s1", "eve", "m1", "screen.watch")]], refused: "second person" },
  { name: "but nobody makes a second person alone", steps: [SECOND, ["kim", "share", share("s1", "eve", "m1", "access.people")]], refused: "second person" },
  { name: "not with everything either", steps: [["kim", "group", group("g1", "*", "fleet:lille")], SECOND, ["kim", "put", put("g1", "eve")]], refused: "second person" },
  { name: "nor by giving a group a say", steps: [["kim", "group", group("g1", "screen.watch", "fleet:lille")], ["kim", "put", put("g1", "eve")], SECOND, ["kim", "group", group("g1", "screen.watch,config.loosen", "fleet:lille")]], refused: "second person" },
  { name: "nor by having one reach a fleet with nothing in it", steps: [["kim", "add-fleet", { id: "new", name: "New", parent: "top" }], ["kim", "group", group("g1", "access.share", "fleet:lille")], ["kim", "put", put("g1", "eve")], SECOND, ["kim", "group", group("g1", "access.share", "fleet:lille,fleet:new")]], refused: "second person" },
  { name: "a group with nobody in it gives nothing", steps: [SECOND, ["kim", "group", group("g1", EVERYTHING, "fleet:top")]], proposals: [] },
  { name: "more for those in a group", steps: [["kim", "group", group("g1", "screen.watch", "fleet:paris")], ["kim", "put", put("g1", "eve")], SECOND, ["kim", "group", group("g1", "screen.watch,screen.control", "fleet:paris")]], refused: "second person" },
  { name: "or farther", steps: [["kim", "group", group("g1", "screen.watch", "fleet:lille")], ["kim", "put", put("g1", "eve")], SECOND, ["kim", "group", group("g1", "screen.watch", "fleet:lille,fleet:paris")]], refused: "second person" },
  { name: "only where it's new counts", steps: [["kim", "group", group("g1", "screen.watch", "fleet:paris")], ["kim", "put", put("g1", "eve")], SECOND, ["kim", "group", group("g1", "screen.watch", "fleet:paris,fleet:lille")]], may: [{ who: "eve", place: "machine:m3", has: ["screen.watch"] }] },
  { name: "less, or another name, takes nobody else", steps: [["kim", "group", group("g1", "screen.watch,screen.control", "fleet:top")], ["kim", "put", put("g1", "eve")], SECOND, ["kim", "group", { ...group("g1", "screen.watch", "fleet:paris"), name: "Fewer" }]], may: [{ who: "eve", place: "machine:m1", has: ["screen.watch"], lacks: ["screen.control"] }] },
  { name: "taking away doesn't", steps: [SECOND, ["pat", "take", { group: "paris-it", person: key("pat") }], ["kim", "remove-group", { id: "both" }]], may: [{ who: "pat", place: "machine:m1", lacks: ["screen.watch"] }] },
  { name: "nor a shorter time", steps: [SECOND, ["kim", "put", put("paris-it", "pat", String(NOW + DAY))]], may: [{ who: "pat", place: "machine:m1", time: NOW + DAY, lacks: ["screen.watch"] }] },
  { name: "a longer one does", steps: [forADay, SECOND, ["kim", "put", put("paris-it", "tom", String(NOW + 2 * DAY))]], refused: "second person" },
  { name: "a share that had a say keeps it", steps: [["kim", "share", share("s1", "eve", "m1", "access.share,screen.watch")], SECOND, ["kim", "share", share("s1", "eve", "m1", "access.share", { until: String(NOW + DAY) })]], may: [{ who: "eve", place: "machine:m1", has: ["access.share"], lacks: ["screen.watch"] }] },
  { name: "but not for somebody else", steps: [["kim", "share", share("s1", "eve", "m1", "access.share")], SECOND, ["kim", "share", share("s1", "tom", "m1", "access.share")]], refused: "second person" },
  { name: "a proposed share for one visit is for one", steps: [["kim", "second-person", { machines: "1", hours: "2" }], propose("kim", "share", share("s1", "eve", "m1", "screen.watch", { once: "1" })), say("nia", "agree", 2)], may: [{ who: "eve", place: "machine:m1", has: ["screen.watch"] }] },
  { name: "adding and moving machines takes nobody else", steps: [SECOND, ["kim", "add-machine", { id: "m5", key: key("machine"), into: "paris" }], ["kim", "move-machine", { id: "m5", into: "lyon" }]], may: [{ who: "lou", place: "machine:m5", has: ["screen.watch"] }] },

  // The rule itself.
  { name: "whoever may do everything sets it", steps: [["nia", "second-person", { machines: "2", hours: "2" }], ["nia", "settings", LOOSER]], refused: "second person" },
  { name: "nobody else does", steps: [["pat", "second-person", { machines: "2", hours: "2" }]], refused: "not allowed" },
  { name: "nobody takes it back alone", steps: [SECOND, ["kim", "second-person", { machines: "-", hours: "-" }]], refused: "second person" },
  { name: "nor for more machines", steps: [SECOND, ["kim", "second-person", { machines: "3", hours: "2" }]], refused: "second person" },
  { name: "nor with a shorter wait", steps: [SECOND, ["kim", "second-person", { machines: "2", hours: "1" }]], refused: "second person" },
  { name: "stricter is fine", steps: [SECOND, ["kim", "second-person", { machines: "1", hours: "168" }], ["kim", "share", share("s1", "eve", "m1", "screen.watch")]], refused: "second person" },
  { name: "two take it back, and what waited is gone", steps: [SECOND, propose("kim", "settings", LOOSER), propose("kim", "second-person", { machines: "-", hours: "-" }), say("nia", "agree", 3), ["kim", "settings", LOOSER]], settings: [{ fleet: "paris", are: "+shell.enabled=true" }], proposals: [] },
  { name: "a rule for no machines", steps: [["kim", "second-person", { machines: "0", hours: "2" }]], refused: "malformed" },
  { name: "a wait of more than a week", steps: [["kim", "second-person", { machines: "1", hours: "169" }]], refused: "malformed" },
  { name: "a rule with half of it off", steps: [["kim", "second-person", { machines: "-", hours: "2" }]], refused: "malformed" },

  // Dropping one, and what's overtaken.
  { name: "whoever proposed it drops it", steps: [SECOND, propose("pat", "put", put("paris-it", "eve")), say("pat", "drop", 2)], proposals: [] },
  { name: "so does whoever could agree", steps: [SECOND, propose("kim", "settings", LOOSER), say("nia", "drop", 2), say("nia", "agree", 2)], refused: "unfit" },
  { name: "and nobody else", steps: [SECOND, propose("kim", "settings", LOOSER), say("pat", "drop", 2)], refused: "not allowed" },
  { name: "one that isn't there can't be dropped", steps: [SECOND, say("kim", "drop", 1)], refused: "unfit" },
  { name: "settings that changed meanwhile overtake it", steps: [SECOND, propose("kim", "settings", LOOSER), ["nia", "settings", settings("paris", "files.enabled=false")], say("nia", "agree", 2)], refused: "unfit" },
  { name: "those of another fleet don't", steps: [SECOND, propose("kim", "settings", LOOSER), ["nia", "settings", settings("lyon", "files.enabled=false")]], proposals: [2] },
  { name: "a group that changed overtakes who's to be in it", steps: [SECOND, propose("kim", "put", put("paris-it", "eve")), propose("kim", "put", put("both", "eve")), ["kim", "group", group("paris-it", "screen.watch", "fleet:paris")]], proposals: [3] },
  { name: "two people wait for the same group", steps: [SECOND, propose("kim", "put", put("paris-it", "eve")), propose("kim", "put", put("paris-it", "tom")), say("nia", "agree", 2)], proposals: [3], may: [{ who: "eve", place: "machine:m1", has: ["screen.watch"] }, { who: "tom", place: "machine:m1", lacks: ["screen.watch"] }] },
  { name: "of two for the same person, one counts", steps: [SECOND, propose("kim", "put", put("paris-it", "eve")), propose("nia", "put", put("paris-it", "eve", String(NOW + DAY))), say("nia", "agree", 2)], proposals: [] },

  // Only permissions of its own.
  {
    name: "a machine with only permissions of its own is out of reach from above",
    steps: [["kim", "own", own("machine:m1", "")]],
    may: [
      { who: "pat", place: "machine:m1", lacks: ["screen.watch"] },
      { who: "nia", place: "machine:m1", lacks: ["screen.watch"] },
      { who: "kim", place: "machine:m1", has: ["*"] },
      { who: "pat", place: "machine:m4", has: ["screen.watch"] },
    ],
  },
  { name: "but for the groups it keeps", steps: [["kim", "own", own("machine:m1", "paris-it")]], may: [{ who: "pat", place: "machine:m1", has: ["screen.watch"] }, { who: "lou", place: "machine:m1", lacks: ["screen.watch"] }] },
  {
    name: "a fleet can as well, for all that's in it",
    steps: [["kim", "own", own("fleet:paris", "")]],
    may: [{ who: "nia", place: "machine:m4", lacks: ["screen.watch"] }, { who: "nia", place: "machine:m2", has: ["screen.watch"] }, { who: "pat", place: "machine:m4", has: ["screen.watch"] }],
  },
  { name: "what's given on the machine itself is its own", steps: [watcher, ["kim", "own", own("machine:m1", "")]], may: [{ who: "ana", place: "machine:m1", has: ["screen.watch"] }] },
  { name: "undone, it's as before", steps: [["kim", "own", own("machine:m1", "")], ["kim", "own", own("machine:m1", null)]], may: [{ who: "pat", place: "machine:m1", has: ["screen.watch"] }] },
  { name: "both have to let a group in", steps: [["kim", "own", own("fleet:north", "")], ["kim", "own", own("machine:m4", "national")]], may: [{ who: "nia", place: "machine:m4", lacks: ["screen.watch"] }] },
  { name: "those over it can say so", steps: [["nia", "own", own("machine:m1", "national")]], may: [{ who: "nia", place: "machine:m1", has: ["screen.watch"] }, { who: "pat", place: "machine:m1", lacks: ["screen.watch"] }] },
  { name: "it takes a permission", steps: [["pat", "own", own("machine:m1", "national,both,paris-it")]], refused: "not allowed" },
  { name: "with it, a site keeps out its own people", steps: [...LEAD, ["ana", "own", own("machine:m1", "national,both,lead")]], may: [{ who: "pat", place: "machine:m1", lacks: ["screen.watch"] }, { who: "nia", place: "machine:m1", has: ["screen.watch"] }] },
  { name: "not those over it", steps: [...LEAD, ["ana", "own", own("machine:m1", "both,lead")]], refused: "not allowed" },
  { name: "nor those with more", steps: [...LEAD, ["ana", "own", own("machine:m1", "national,lead")]], refused: "not allowed" },
  { name: "nor for all of the site", steps: [...LEAD, ["ana", "own", own("fleet:paris", "national")]], refused: "not allowed" },
  { name: "nor does it let those over it in again", steps: [...LEAD, ["kim", "own", own("machine:m1", "lead")], ["ana", "own", own("machine:m1", "lead,national")]], refused: "not allowed" },
  { name: "it lets its own people in again", steps: [...LEAD, ["kim", "own", own("machine:m1", "lead")], ["ana", "own", own("machine:m1", "lead,paris-it")]], may: [{ who: "pat", place: "machine:m1", has: ["screen.watch"] }] },
  { name: "not when they're there for a day", steps: [...LEAD, ["kim", "put", put("lead", "tom", String(NOW + DAY))], ["kim", "own", own("machine:m1", "lead")], ["tom", "own", own("machine:m1", "lead,paris-it")]], refused: "not allowed" },
  { name: "though they can keep them out", steps: [...LEAD, ["kim", "put", put("lead", "tom", String(NOW + DAY))], ["tom", "own", own("machine:m1", "national,both,lead")]], may: [{ who: "pat", place: "machine:m1", lacks: ["screen.watch"] }] },
  { name: "nobody who's kept out joins a group that isn't", steps: [["kim", "own", own("machine:m1", "paris-it")], ["nia", "put", put("paris-it", "nia")]], refused: "not allowed" },
  { name: "nor changes one", steps: [["kim", "own", own("machine:m1", "paris-it")], ["nia", "group", { id: "paris-it", name: "Paris IT", permissions: EVERYTHING, covers: "fleet:paris" }]], refused: "not allowed" },
  { name: "nor makes one get there", steps: [["kim", "group", group("g1", "screen.watch", "fleet:lyon")], ["kim", "own", own("machine:m1", "g1")], ["nia", "group", group("g1", "screen.watch", "fleet:paris")]], refused: "not allowed" },
  { name: "nor shares it, or gives it to a new one", steps: [["kim", "own", own("machine:m1", "")], ["nia", "group", group("g1", "screen.watch", "machine:m1")]], refused: "not allowed" },
  { name: "nor moves it to where they'd reach it", steps: [["kim", "own", own("machine:m1", "")], ["nia", "move-machine", { id: "m1", into: "lyon" }]], refused: "not allowed" },
  { name: "those who aren't kept out can still change the rest", steps: [["kim", "own", own("machine:m1", "paris-it")], ["nia", "put", put("both", "ana")], ["pat", "put", put("paris-it", "eve")]], may: [{ who: "eve", place: "machine:m1", has: ["screen.watch"] }, { who: "ana", place: "machine:m1", lacks: ["screen.watch"] }] },
  {
    name: "a machine that moves stays as closed as it was",
    steps: [["kim", "group", group("movers", "machines.move", "machine:m1,fleet:lyon")], ["kim", "put", put("movers", "tom")], ["kim", "own", own("machine:m1", "")], ["tom", "move-machine", { id: "m1", into: "lyon" }]],
    may: [{ who: "lou", place: "machine:m1", lacks: ["screen.watch"] }, { who: "tom", place: "machine:m1", has: ["machines.move"] }],
  },
  {
    name: "another group with the same id isn't kept",
    steps: [["kim", "own", own("machine:m1", "paris-it")], ["kim", "remove-group", { id: "paris-it" }], ["kim", "group", group("paris-it", SITE, "fleet:paris")], ["kim", "put", put("paris-it", "pat")]],
    may: [{ who: "pat", place: "machine:m1", lacks: ["screen.watch"] }, { who: "pat", place: "machine:m4", has: ["screen.watch"] }],
  },
  {
    name: "nor after all it covered is gone",
    steps: [["kim", "group", group("g1", "screen.watch", "fleet:north")], ["kim", "own", own("machine:m1", "g1")], ["kim", "remove-machine", { id: "m4" }], ["kim", "remove-fleet", { id: "north" }], ["kim", "group", group("g1", "screen.watch", "fleet:paris")], ["kim", "put", put("g1", "ana")]],
    may: [{ who: "ana", place: "machine:m1", lacks: ["screen.watch"] }],
  },
  { name: "its settings still come from above", steps: [["kim", "own", own("fleet:paris", "")], ["kim", "settings", settings("top", "files.enabled=false")]], settings: [{ fleet: "paris", are: "files.enabled=false" }] },
  { name: "nothing is above the top fleet", steps: [["kim", "own", own("fleet:top", "")]], refused: "unfit" },
  { name: "nor above what isn't there", steps: [["kim", "own", own("machine:m9", "")]], refused: "unfit" },
  { name: "it keeps groups that are there", steps: [["kim", "own", own("machine:m1", "g9")]], refused: "unfit" },
  { name: "and no share", steps: [watcher, ["kim", "own", own("machine:m1", "s1")]], refused: "unfit" },
  { name: "saying what it is already is nothing", steps: [["kim", "own", own("machine:m1", "both,paris-it")], ["kim", "own", own("machine:m1", "paris-it,both")]], refused: "unfit" },
  { name: "nor that it's open when it is", steps: [["kim", "own", own("machine:m1", null)]], refused: "unfit" },
  { name: "open to all, but for some", steps: [["kim", "own", { place: "machine:m1", on: "0", kept: "paris-it" }]], refused: "malformed" },
  { name: "neither open nor closed", steps: [["kim", "own", { place: "machine:m1", on: "2", kept: "" }]], refused: "malformed" },
  { name: "of two places at once", steps: [["kim", "own", own("machine:m1,machine:m2", "")]], refused: "malformed" },
  {
    name: "letting people in again is new to a machine, and keeping them out isn't",
    steps: [["kim", "own", own("machine:m1", "national,both")], ["kim", "own", own("machine:m1", "national,both,paris-it")]],
    gains: [{ machine: "m1", last: 1, people: { "pat@example.com": sorted(SITE) } }, { machine: "m1", last: 2 }, { machine: "m4", last: 1 }],
  },
  { name: "letting in those who decide takes a second person", steps: [SECOND, ["kim", "own", own("machine:m1", "")], ["kim", "own", own("machine:m1", null)]], refused: "second person" },
  { name: "or letting anyone in on many machines", steps: [["kim", "group", group("g1", "screen.watch", "fleet:top")], ["kim", "put", put("g1", "eve")], SECOND, ["kim", "own", own("fleet:paris", "national")], ["kim", "own", own("fleet:paris", "national,g1")]], refused: "second person" },
  { name: "on a few, it doesn't", steps: [["kim", "group", group("g1", "screen.watch", "fleet:top")], ["kim", "put", put("g1", "eve")], SECOND, ["kim", "own", own("machine:m1", "national")], ["kim", "own", own("machine:m1", "national,g1")]], may: [{ who: "eve", place: "machine:m1", has: ["screen.watch"] }] },
  { name: "a second person agrees to that", steps: [SECOND, ["kim", "own", own("machine:m1", "")], propose("kim", "own", own("machine:m1", null)), say("nia", "agree", 3)], may: [{ who: "pat", place: "machine:m1", has: ["screen.watch"] }], proposals: [] },
  { name: "and it's overtaken when that changes", steps: [["kim", "group", group("g1", "screen.watch", "fleet:paris")], ["kim", "put", put("g1", "eve")], SECOND, ["kim", "own", own("machine:m1", "")], propose("kim", "own", own("machine:m1", null)), ["kim", "own", own("machine:m1", "g1")]], proposals: [] },

  // Handing it over.
  { name: "a fleet that's held out has the same owner", steps: [["kim", "offer", offer("ana")]], owner: "kim", offered: "ana", may: [{ who: "ana", place: "machine:m1", lacks: ["screen.watch"] }, { who: "kim", place: "machine:m1", has: ["*"] }] },
  {
    name: "until they take it",
    steps: [["kim", "offer", offer("ana")], taken("ana")],
    owner: "ana",
    may: [{ who: "ana", place: "machine:m4", has: ["*", "terminal.open@system"] }, { who: "kim", place: "machine:m4", lacks: ["screen.watch"] }, { who: "pat", place: "machine:m1", has: ["screen.watch"] }],
  },
  {
    name: "whoever had it may stay, with everything",
    steps: [["kim", "offer", offer("ana", "were")], taken("ana")],
    owner: "ana",
    may: [{ who: "kim", place: "machine:m4", has: ["*", "terminal.open@any", "terminal.open@system"] }],
  },
  { name: "and be taken out like anybody", steps: [["kim", "offer", offer("ana", "were")], taken("ana"), ["ana", "take", { group: "were", person: key("kim") }]], owner: "ana", may: [{ who: "kim", place: "machine:m1", lacks: ["screen.watch"] }] },
  { name: "they keep nothing else they were in", steps: [["kim", "put", put("paris-it", "kim")], ["kim", "offer", offer("ana")], taken("ana")], may: [{ who: "kim", place: "machine:m1", lacks: ["screen.watch"] }] },
  { name: "nor does the new owner, who hands it on", steps: [["kim", "offer", offer("nia")], taken("nia"), ["nia", "offer", offer("ana")], taken("ana")], owner: "ana", may: [{ who: "nia", place: "machine:m1", lacks: ["screen.watch"] }] },
  { name: "nor what was shared with them", steps: [watcher, ["kim", "offer", offer("ana")], taken("ana"), ["ana", "offer", offer("kim")], taken("kim")], owner: "kim", may: [{ who: "ana", place: "machine:m1", lacks: ["screen.watch"] }] },
  { name: "it's only for who it was held out to", steps: [["kim", "offer", offer("ana")], taken("eve")], refused: "not allowed", owner: "kim", offered: "ana" },
  { name: "not for its owner to keep", steps: [["kim", "offer", offer("ana")], taken("kim")], refused: "not allowed" },
  { name: "nor for anyone, if it wasn't", steps: [taken("ana")], refused: "unfit" },
  { name: "the last one it was held out to", steps: [["kim", "offer", offer("ana")], ["kim", "offer", offer("eve")], taken("ana")], refused: "not allowed", offered: "eve", owner: "kim" },
  { name: "nobody else holds it out, whatever they may do", steps: [["nia", "offer", offer("ana")]], refused: "not allowed" },
  { name: "nor to its owner", steps: [["kim", "offer", offer("kim")]], refused: "unfit" },
  { name: "nor staying in a group that's there", steps: [["kim", "offer", offer("ana", "paris-it")]], refused: "unfit" },
  { name: "or was made since", steps: [["kim", "offer", offer("ana", "g1")], ["pat", "group", group("g1", "screen.watch", "fleet:paris")], taken("ana")], refused: "unfit", owner: "kim", offered: "ana" },
  { name: "nor in one that isn't an id", steps: [["kim", "offer", offer("ana", "a group")]], refused: "malformed" },
  { name: "what's held out can be taken back", steps: [["kim", "offer", offer("ana")], ["kim", "end-offer", {}], taken("ana")], refused: "unfit", owner: "kim" },
  { name: "turned down", steps: [["kim", "offer", offer("ana")], ["ana", "end-offer", {}]], owner: "kim" },
  { name: "or stopped by whoever may do everything", steps: [["kim", "offer", offer("ana")], ["nia", "end-offer", {}]], owner: "kim" },
  { name: "not by others", steps: [["kim", "offer", offer("ana")], ["pat", "end-offer", {}]], refused: "not allowed", owner: "kim", offered: "ana" },
  { name: "nor if it isn't held out", steps: [["kim", "end-offer", {}]], refused: "unfit" },
  { name: "it's held out for thirty days", steps: [["kim", "offer", offer("ana")], taken("ana", NOW + 30 * DAY - 1)], owner: "ana" },
  { name: "and no longer", steps: [["kim", "offer", offer("ana")], taken("ana", NOW + 30 * DAY)], refused: "unfit" },
  { name: "whoever had it changes nothing after that", steps: [["kim", "offer", offer("ana")], taken("ana"), ["kim", "add-fleet", { id: "f9", name: "Mine", parent: "top" }]], refused: "not allowed" },
  { name: "nor takes it back", steps: [["kim", "offer", offer("ana", "were")], taken("ana"), ["kim", "offer", offer("kim")]], refused: "not allowed" },
  { name: "taking it says nothing more", steps: [["kim", "offer", offer("ana")], ["ana", "take-over", { stays: "" }]], refused: "malformed" },
  {
    name: "to a machine, a new owner is somebody new",
    steps: [["kim", "offer", offer("ana", "were")], taken("ana")],
    gains: [{ machine: "m1", last: 1, people: { "ana@example.com": "*,*@*" } }, { machine: "m1", last: 2, people: { "ana@example.com": "*,*@*" } }],
  },
  { name: "but for what they had already", steps: [["kim", "offer", offer("nia")], taken("nia")], gains: [{ machine: "m1", last: 1, people: { "nia@example.com": "*@*" } }] },
  { name: "holding it out is nothing new to one", steps: [["kim", "offer", offer("ana")]], gains: [{ machine: "m1", last: 1 }] },
  { name: "it takes a second person too", steps: [SECOND, ["kim", "offer", offer("ana")]], refused: "second person" },
  {
    name: "whoever may do everything",
    steps: [SECOND, propose("kim", "offer", offer("ana")), say("nia", "agree", 2), taken("ana")],
    owner: "ana",
    proposals: [],
  },
  { name: "who can propose none themselves", steps: [SECOND, propose("nia", "offer", offer("ana"))], refused: "not allowed" },
  {
    name: "and nobody less",
    steps: [SECOND, propose("kim", "offer", offer("ana"))],
    owner: "kim",
    proposals: [2],
    says: [{ proposal: 2, agree: ["nia"], drop: ["kim", "nia"], neither: ["pat", "ana"], alone: NOW + 2 * HOUR }],
  },
  { name: "or the owner alone, later", steps: [SECOND, propose("kim", "offer", offer("ana")), say("kim", "agree", 2, NOW + 2 * HOUR)], owner: "kim", offered: "ana" },
  { name: "one that's held out ends what was proposed of another", steps: [SECOND, propose("kim", "offer", offer("ana")), propose("kim", "offer", offer("eve")), say("nia", "agree", 2)], owner: "kim", offered: "ana", proposals: [] },
  {
    name: "what whoever had it proposed goes with them",
    steps: [["kim", "offer", offer("ana", "were")], SECOND, propose("kim", "settings", LOOSER), propose("nia", "settings", settings("lyon", "+shell.enabled=true")), taken("ana")],
    owner: "ana",
    proposals: [4],
  },

  // Enrolment keys.
  {
    name: "a machine adds itself with a key",
    steps: [["pat", "add-key", file("north")], joins("m5", "north"), joins("m6", "north", NOW + DAY - 1)],
    may: [{ who: "pat", place: "machine:m6", time: NOW + DAY, has: ["screen.watch"] }, { who: "file", place: "machine:m5", lacks: ["screen.watch"] }],
    keys: { k1: 2 },
  },
  { name: "as many as it's for", steps: [["pat", "add-key", file("north")], joins("m5", "north"), joins("m6", "north"), joins("m7", "north")], refused: "not allowed", keys: { k1: 2 } },
  { name: "those that are gone again count", steps: [["pat", "add-key", file("north", { machines: "1" })], joins("m5", "north"), ["pat", "remove-machine", { id: "m5" }], joins("m5", "north")], refused: "not allowed" },
  { name: "until its last day", steps: [["pat", "add-key", file("north")], joins("m5", "north", NOW + DAY)], refused: "not allowed" },
  { name: "where it says", steps: [["pat", "add-key", file("paris")], joins("m5", "lyon")], refused: "not allowed" },
  { name: "and not in a fleet inside it", steps: [["pat", "add-key", file("paris")], joins("m5", "north")], refused: "not allowed" },
  { name: "a key nobody made adds none", steps: [joins("m5", "north")], refused: "not allowed" },
  { name: "it's for where one may add machines", steps: [["pat", "add-key", file("lille")]], refused: "not allowed" },
  { name: "whoever may add them there can stop it", steps: [["pat", "add-key", file("paris")], joins("m5", "paris"), ["lou", "remove-key", { id: "k1" }]], keys: {}, may: [{ who: "pat", place: "machine:m5", has: ["screen.watch"] }] },
  { name: "somebody from another site can't", steps: [["kim", "add-key", file("lille")], ["pat", "remove-key", { id: "k1" }]], refused: "not allowed", keys: { k1: 0 } },
  { name: "a stopped one adds none", steps: [["pat", "add-key", file("paris")], ["pat", "remove-key", { id: "k1" }], joins("m5", "paris")], refused: "not allowed" },
  { name: "nor one whose maker may no longer", steps: [["kim", "put", put("paris-it", "tom")], ["tom", "add-key", file("paris")], joins("m5", "paris"), ["kim", "take", { group: "paris-it", person: key("tom") }], joins("m6", "paris")], refused: "not allowed", keys: { k1: 1 } },
  { name: "or whose maker only could for a day", steps: [forADay, ["tom", "add-key", file("paris", { until: String(NOW + 2 * DAY) })], joins("m5", "paris", NOW + DAY)], refused: "not allowed" },
  { name: "it takes out none", steps: [["pat", "add-key", file("paris")], ["file", "remove-machine", { id: "m1" }]], refused: "not allowed" },
  { name: "makes no other", steps: [["pat", "add-key", file("paris")], ["file", "add-key", file("paris", { id: "k2", key: key("another") })]], refused: "not allowed" },
  { name: "and stops none", steps: [["pat", "add-key", file("paris")], ["file", "remove-key", { id: "k1" }]], refused: "not allowed" },
  { name: "nor is it somebody else who agrees", steps: [SECOND, ["pat", "add-key", file("paris")], propose("kim", "settings", LOOSER), say("file", "agree", 3)], refused: "not allowed" },
  { name: "making one takes nobody else", steps: [SECOND, ["pat", "add-key", file("paris", { machines: "500" })], joins("m5", "paris")], keys: { k1: 1 } },
  { name: "two at once", steps: [["pat", "add-key", file("paris")], ["kim", "add-key", file("lille", { id: "k2", key: key("another") })], joins("m5", "paris")], keys: { k1: 1, k2: 0 } },
  { name: "the same key twice", steps: [["pat", "add-key", file("paris")], ["kim", "add-key", file("lille", { id: "k2" })]], refused: "unfit" },
  { name: "or by the same id", steps: [["pat", "add-key", file("paris")], ["kim", "add-key", file("lille", { key: key("another") })]], refused: "unfit" },
  { name: "a key for a fleet that isn't there", steps: [["kim", "add-key", file("nice")]], refused: "unfit" },
  { name: "it goes with its fleet", steps: [["kim", "add-fleet", { id: "nice", name: "Nice", parent: "top" }], ["kim", "add-key", file("nice")], ["kim", "remove-fleet", { id: "nice" }], ["kim", "add-fleet", { id: "nice", name: "Nice", parent: "top" }], joins("m5", "nice")], refused: "not allowed", keys: {} },
  { name: "one that's over already", steps: [["kim", "add-key", file("paris", { until: String(NOW) })]], refused: "unfit" },
  { name: "one for no machines", steps: [["kim", "add-key", file("paris", { machines: "0" })]], refused: "malformed" },
  { name: "or without an end", steps: [["kim", "add-key", file("paris", { until: "-" })]], refused: "malformed" },
  { name: "stopping one that isn't there", steps: [["kim", "remove-key", { id: "k1" }]], refused: "unfit" },

  // The first change.
  { name: "a fleet of one's own", new: true, steps: [["eve", "create", { name: "Eve's", address: "eve@example.com" }]], may: [{ who: "eve", place: "fleet:top", has: ["*"] }, { who: "kim", place: "fleet:top", lacks: ["screen.watch"] }] },
  { name: "that doesn't start at one", new: true, steps: [["eve", "create", { name: "Eve's", address: "eve@example.com" }, { raw: { number: "2" } }]], refused: "order" },
  { name: "that follows something", new: true, steps: [["eve", "create", { name: "Eve's", address: "eve@example.com" }, { raw: { previous: "" } }]], refused: "order" },
  { name: "that isn't the making of it", new: true, steps: [["eve", "remove-machine", { id: "m1" }]], refused: "unfit" },
  { name: "and can't be undone, empty as it is", new: true, steps: [["eve", "create", { name: "Eve's", address: "eve@example.com" }], ["eve", "remove-fleet", { id: "top" }]], refused: "unfit" },
  { name: "that somebody else signed", new: true, steps: [["eve", "create", { name: "Eve's", address: "eve@example.com" }, { signer: "kim" }]], refused: "signature" },
];

// --- Signing them -------------------------------------------------------------

async function signAll(steps: Step[], after: Signed[]): Promise<Signed[]> {
  const list = [...after];
  for (const [by, change, fields, twist = {}] of steps) {
    const last = list.at(-1);
    const all: Fields = {
      fleet: "top",
      number: String(list.length + 1),
      previous: last === undefined ? "-" : toBase64(await sha256(utf8(last.statement))),
      by: key(by),
      time: String(NOW),
      change,
      ...fields,
      ...twist.raw,
    };
    const text = (twist.text ?? ((same: string) => same))(statement("hawk-fleet-v1", Object.entries(all)));
    const { privateKey } = keys.get(twist.signer ?? by) ?? {};
    if (privateKey === undefined) throw new Error(`nobody is called ${by}`);
    list.push({ statement: text, signature: twist.signature ?? toBase64(await sign(privateKey, text)) });
  }
  return list.slice(after.length);
}

const base = await signAll(BASE, []);
const cases = [];
for (const { name, steps, refused = null, may = [], settings: held = [], gains = [], both = [], proposals = null, owner = null, offered = null, keys: used = null, says = [], new: fresh = false } of CASES) {
  cases.push({
    name,
    new: fresh,
    changes: await signAll(steps, fresh ? [] : base),
    refused,
    may: may.map(({ who, place, time = NOW, has = [], lacks = [] }) => ({ who: key(who), place, time, has, lacks })),
    settings: held,
    gains: gains.map(({ machine, last, people = {}, settings: loose = "" }) => ({
      machine, after: BASE.length + steps.length - last, people, settings: loose,
    })),
    both,
    proposals: proposals?.map((step) => BASE.length + step) ?? null,
    owner: owner === null ? null : key(owner),
    offered: offered === null ? null : key(offered),
    keys: used,
    says: says.map(({ proposal, time = NOW, agree = [], drop = [], neither = [], alone = null }) => ({
      proposal: BASE.length + proposal, time, agree: agree.map(key), drop: drop.map(key), neither: neither.map(key), alone,
    })),
  });
}
const names = new Set(cases.map(({ name }) => name));
if (names.size !== cases.length) throw new Error("two cases have the same name");
writeFileSync(new URL("fleet.json", import.meta.url), `${JSON.stringify({ base, cases }, null, 1)}\n`);
console.log(`${cases.length} cases`);
