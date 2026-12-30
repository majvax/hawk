// Who may do what on the machines of a top fleet: its list of changes, each
// signed by who made it, read from the start. The relay keeps the list but
// has no say in it. A change its author wasn't allowed to make ends it.
//
// The same rules are in client/src/fleet.rs, which says more, and in
// agent/windows/service/fleet.cpp. client/tests/fleet.json holds all three to
// them: change them together.

import type { SignedStatement } from "../api.js";
import { fromBase64, isPublicKey, parseStatement, sha256, statement, toBase64, utf8, verify } from "./crypto.js";

const CONTEXT = "hawk-fleet-v1";
// In every change.
const COMMON = 6;
const MAX_STATEMENT = 64 * 1024;
// What makes somebody a second person: giving it takes one, however few
// machines it's for.
const DECIDES = ["access.share", "access.people", "access.groups", "config.loosen"];
// How long a proposal can be agreed to, in seconds.
const LASTS = 30 * 86_400;
const HOUR = 3600;

// "order": it doesn't follow the newest, somebody else's came first.
// "unknown": made by a newer Hawk. "unfit": about something that isn't there,
// or is already. "second person": they may, but only propose it, as somebody
// else has to agree.
export type Refusal = "malformed" | "signature" | "order" | "unknown" | "unfit" | "not allowed" | "second person";

export class Refused extends Error {
  constructor(readonly why: Refusal) {
    super(why);
  }
}

// `fleet:ID`, with all that's in it, or `machine:ID`.
export type Place = `fleet:${string}` | `machine:${string}`;

// What someone may do: `screen.watch`, or with the account of the computer it's
// done as, `terminal.open@user` (see fleet.rs).
export class Permissions {
  constructor(private readonly all: ReadonlySet<string>) {}

  // The owner's. `*@*` can't be given: accounts of kinds to come are in it.
  static readonly everything = new Permissions(new Set(["*", "*@*"]));

  has(permission: string): boolean {
    const at = permission.indexOf("@");
    if (at < 0) return this.all.has(permission) || this.all.has("*");
    if (this.all.has("*@*")) return true;
    const account = permission.slice(at + 1);
    const any = account === "user" || account === "password" || account.startsWith("account:");
    return [permission.slice(0, at), "*"].some(
      (name) => this.all.has(`${name}@${account}`) || (any && this.all.has(`${name}@any`)),
    );
  }

  // Whether they may as some account or other: which, the machine checks once
  // it's asked.
  hasAsAny(name: string): boolean {
    return this.list().some((permission) => permission.startsWith(`${name}@`) || permission.startsWith("*@"));
  }

  // As a machine's answer says it; null if it isn't written as it should be.
  static read(text: string): Permissions | null {
    const all = text === "" ? [] : text.split(",");
    return all.every((permission) => permission === "*@*" || isPermission(permission)) ? new Permissions(new Set(all)) : null;
  }

  includes(other: Permissions): boolean {
    return [...other.all].every((permission) => this.has(permission));
  }

  list(): string[] {
    return [...this.all];
  }
}

export interface Setting {
  value: string;
  // Whoever signed it says that it lets people do more than the other values
  // would. A machine that finds one unsaid takes the strictest value instead.
  looser: boolean;
}

// What a fleet says of its machines' settings, by name: `shell.enabled`. In a
// change they're `shell.enabled=false`, with a `+` before those that let
// people do more (see fleet.rs).
export type Settings = ReadonlyMap<string, Setting>;

export function readSettings(text: string): Settings | null {
  const all = new Map<string, Setting>();
  for (const item of text === "" ? [] : text.split(",")) {
    const [, plus, key, value] = /^(\+?)([a-z_]+\.[a-z_]+)=([a-z0-9-]{1,40})$/.exec(item) ?? [];
    // Twice would be two answers.
    if (key === undefined || value === undefined || all.has(key)) return null;
    all.set(key, { value, looser: plus === "+" });
  }
  return all;
}

// In the order every reader writes them.
export const writeSettings = (settings: Settings): string =>
  [...settings]
    .sort(([a], [b]) => (a < b ? -1 : 1))
    .map(([key, { value, looser }]) => `${looser ? "+" : ""}${key}=${value}`)
    .join(",");

// Whether they may let people do more than `before` did: something says so, or
// something that didn't is gone, and may have held them back.
export function loosens(settings: Settings, before: Settings): boolean {
  const same = (key: string, { value }: Setting): boolean => {
    const old = before.get(key);
    return old !== undefined && old.looser && old.value === value;
  };
  return (
    [...settings].some(([key, setting]) => setting.looser && !same(key, setting)) ||
    [...before].some(([key, { looser }]) => !looser && !settings.has(key))
  );
}

export interface Inner {
  name: string;
  // null for the top one.
  parent: string | null;
  // For the machines in it, and in the fleets inside that don't say otherwise.
  settings: Settings;
  own: Own;
}

export interface FleetMachine {
  // Its public key (base64), which whoever added it vouches for.
  key: string;
  fleet: string;
  own: Own;
}

// Whether somewhere has only permissions of its own: then groups that cover
// what's above it reach no further, but for these, by id. null while they all
// do. The owner always does.
export type Own = ReadonlySet<string> | null;

const keepsOut = (own: Own, group: string): boolean => own !== null && !own.has(group);

export interface Member {
  address: string;
  // Unix seconds; null for right away, and until they're taken out.
  from: number | null;
  until: number | null;
}

export interface Group {
  // null for a share: one person, for one machine.
  name: string | null;
  // A share that ends when they leave: the change that made it so.
  once: number | null;
  permissions: Permissions;
  covers: ReadonlySet<Place>;
  // By public key (base64).
  people: ReadonlyMap<string, Member>;
}

// Which changes take a second person: those that turn on what lets people do
// more, and those that give somebody access to this many machines or more.
export interface SecondPerson {
  machines: number;
  // After how many hours the owner may agree to their own.
  hours: number;
}

// A change that waits for a second person.
export interface Proposal {
  // Whose it is: their public key (base64).
  by: string;
  time: number;
  kind: string;
  // What that kind of change needs.
  fields: ReadonlyMap<string, string>;
}

// The whole fleet, held out to who may be its next owner.
export interface Offer {
  // Their public key (base64).
  to: string;
  address: string;
  // The group that's made for the owner then, with every permission. null if
  // they keep nothing.
  stays: string | null;
  time: number;
}

// An enrolment key: whoever has its private half, in a setup file, adds machines
// with it, and can do nothing else. Each machine signs for itself.
export interface Key {
  name: string;
  // Its public half (base64).
  key: string;
  // The fleet it adds them to: that one, and none inside.
  into: string;
  // Who made it: their public key (base64). It works for as long as they may add
  // machines there themselves.
  by: string;
  // How many it's for, and how many it added.
  machines: number;
  used: number;
  // Unix seconds.
  until: number;
}

export type Given = Pick<Group, "permissions" | "covers">;

// A top fleet, as of its newest change.
export class Fleet {
  readonly fleets = new Map<string, Inner>();
  readonly machines = new Map<string, FleetMachine>();
  readonly groups = new Map<string, Group>();
  // null while nothing takes a second person.
  second: SecondPerson | null = null;
  // Those that wait for one, by the number of the change that proposed it.
  readonly proposals = new Map<number, Proposal>();
  // It has the same owner until somebody takes it.
  offer: Offer | null = null;
  // By id.
  readonly keys = new Map<string, Key>();

  private constructor(
    readonly id: string,
    // The owner's public key (base64).
    public owner: string,
    public ownerAddress: string,
    // Of the newest change, with its hash and its time (unix seconds).
    public number: number,
    public head: string,
    public time: number,
  ) {}

  // From its first change. That it's the right one is for the caller to know.
  static async start(first: SignedStatement): Promise<Fleet> {
    const change = await Change.read(first);
    if (change.number !== 1 || change.previous !== "-") throw new Refused("order");
    if (change.kind !== "create") throw new Refused("unfit");
    change.hasOnly("name", "address");
    const [name, address] = [change.text("name"), change.text("address")];
    const fleet = new Fleet(change.fleet, change.by, address, 1, change.hash, change.time);
    fleet.fleets.set(change.fleet, { name, parent: null, settings: new Map(), own: null });
    return fleet;
  }

  // As far as the list holds up, and why it doesn't further.
  static async read(changes: SignedStatement[]): Promise<{ fleet: Fleet | null; refused: Refusal | null }> {
    let fleet: Fleet | null = null;
    try {
      for (const change of changes) {
        if (fleet === null) fleet = await Fleet.start(change);
        else await fleet.add(change);
      }
    } catch (error) {
      if (!(error instanceof Refused)) throw error;
      return { fleet, refused: error.why };
    }
    return { fleet, refused: null };
  }

  // To add to, leaving this one as it is. Groups are never changed in place.
  copy(): Fleet {
    const copy = new Fleet(this.id, this.owner, this.ownerAddress, this.number, this.head, this.time);
    for (const [id, inner] of this.fleets) copy.fleets.set(id, inner);
    for (const [id, machine] of this.machines) copy.machines.set(id, machine);
    for (const [id, group] of this.groups) copy.groups.set(id, group);
    for (const [number, proposal] of this.proposals) copy.proposals.set(number, proposal);
    copy.second = this.second;
    copy.offer = this.offer;
    for (const [id, key] of this.keys) copy.keys.set(id, key);
    return copy;
  }

  // Takes in the next change; nothing is different if it's refused.
  async add(signed: SignedStatement): Promise<void> {
    const change = await Change.read(signed);
    const follows = change.fleet === this.id && change.number === this.number + 1 && change.previous === this.head;
    if (!follows || change.time < this.time) throw new Refused("order");
    if (change.kind === "propose") this.propose(change);
    else if (change.kind === "agree") this.agree(change);
    else if (change.kind === "drop") this.drop(change);
    else this.apply(change, false);
    this.number = change.number;
    this.head = change.hash;
    this.time = change.time;
  }

  // What `person` (their key, base64) may do there at `time`.
  permissions(person: string, place: Place, time: number): Permissions {
    return this.held(person, place, time, time);
  }

  // Whether a key still adds machines at `time`.
  works({ by, into, machines, used, until }: Key, time: number): boolean {
    return time < until && used < machines && this.permissions(by, `fleet:${into}`, time).has("machines.add");
  }

  // The next change, to sign as `by`. `now` is in unix seconds.
  next(by: string, now: number, kind: string, fields: [string, string][]): string {
    return write(this.id, this.number + 1, this.head, by, Math.max(now, this.time), kind, fields);
  }

  // Those they have at `time`, and keep until `until` at least.
  private held(person: string, place: Place, time: number, until: number | null): Permissions {
    if (person === this.owner) return Permissions.everything;
    const held = new Set<string>();
    for (const [id, { people, permissions, covers }] of this.groups) {
      const member = people.get(person);
      if (member === undefined || (member.from !== null && time < member.from)) continue;
      if (member.until !== null && (time >= member.until || until === null || until > member.until)) continue;
      if (this.reaches(id, covers, place)) for (const permission of permissions.list()) held.add(permission);
    }
    return new Permissions(held);
  }

  // Whether a group that covers this gets there. null for one that's new.
  reaches(group: string | null, covers: ReadonlySet<Place>, place: Place): boolean {
    const id = place.slice(place.indexOf(":") + 1);
    let fleet: string | null | undefined = id;
    if (place.startsWith("machine:")) {
      const machine = this.machines.get(id);
      if (machine === undefined) return false;
      if (covers.has(place)) return true;
      if (keepsOut(machine.own, group ?? "")) return false;
      fleet = machine.fleet;
    }
    while (typeof fleet === "string") {
      const inner = this.fleets.get(fleet);
      if (inner === undefined) return false;
      if (covers.has(`fleet:${fleet}`)) return true;
      if (keepsOut(inner.own, group ?? "")) return false;
      fleet = inner.parent;
    }
    return false;
  }

  // Where a group that covers this gives something that doesn't come from
  // above: what it covers, and what lets it in though it has only permissions of
  // its own. Whoever changes it needs a say in each: else those who are kept out
  // would let themselves into it.
  private felt(group: string | null, covers: ReadonlySet<Place>): Place[] {
    const owns: [Place, Own][] = [
      ...[...this.fleets].map(([id, { own }]): [Place, Own] => [`fleet:${id}`, own]),
      ...[...this.machines].map(([id, { own }]): [Place, Own] => [`machine:${id}`, own]),
    ];
    const letsIn = ([place, own]: [Place, Own]): boolean =>
      group !== null && own !== null && own.has(group) && this.reaches(group, covers, place);
    return [...covers, ...owns.filter(letsIn).map(([place]) => place)];
  }

  // What a place says of those from above, and which fleet it's in. null for the
  // top one, or if it isn't there.
  own(place: Place): { own: Own; above: string } | null {
    const id = place.slice(place.indexOf(":") + 1);
    if (place.startsWith("machine:")) {
      const machine = this.machines.get(id);
      return machine === undefined ? null : { own: machine.own, above: machine.fleet };
    }
    const inner = this.fleets.get(id);
    return inner === undefined || inner.parent === null ? null : { own: inner.own, above: inner.parent };
  }

  // With this said there of those from above.
  withOwn(place: Place, own: Own): Fleet {
    const [after, id] = [this.copy(), place.slice(place.indexOf(":") + 1)];
    const [inner, machine] = [this.fleets.get(id), this.machines.get(id)];
    if (place.startsWith("machine:")) {
      if (machine !== undefined) after.machines.set(id, { ...machine, own });
    } else if (inner !== undefined) after.fleets.set(id, { ...inner, own });
    return after;
  }

  // Whether `by` may keep a group out of what's in `above`, or let it in: they
  // could do so where it comes from, so a site can't keep out those over it.
  mayKeepOut(by: string, { covers, permissions }: Given, above: string, time: number, until: number | null): boolean {
    return this.upwards(above).every(({ id }) => {
      if (!covers.has(`fleet:${id}`)) return true;
      const held = this.held(by, `fleet:${id}`, time, until);
      return held.has("access.own") && held.includes(permissions);
    });
  }

  // `fleet` and those it's in, up to the top one.
  upwards(fleet: string): { id: string; inner: Inner }[] {
    const all: { id: string; inner: Inner }[] = [];
    for (let id: string | null = fleet; id !== null; ) {
      const inner: Inner | undefined = this.fleets.get(id);
      if (inner === undefined) break;
      all.push({ id, inner });
      id = inner.parent;
    }
    return all;
  }

  // What holds for machines in `fleet`: of each setting, what the nearest says
  // that says something.
  settings(fleet: string): Settings {
    return new Map(this.upwards(fleet).reverse().flatMap(({ inner }) => [...inner.settings]));
  }

  has(place: Place): boolean {
    const id = place.slice(place.indexOf(":") + 1);
    return place.startsWith("machine:") ? this.machines.has(id) : this.fleets.has(id);
  }

  // Whether `by` may make this change at `time`, and if so whether by
  // themselves.
  allows(by: string, kind: string, fields: [string, string][], time: number): "alone" | "with another" | null {
    const why = this.refusal(Change.of({ by, time, kind, fields: new Map(fields) }, by, time, this.number + 1), false);
    return why === null ? "alone" : why === "second person" ? "with another" : null;
  }

  // Whether `by` could agree to a proposal at `time`, or drop it.
  mayAgree(number: number, by: string, time: number): boolean {
    try {
      this.checkAgreed(number, by, time, this.number + 1);
      return true;
    } catch (error) {
      if (error instanceof Refused) return false;
      throw error;
    }
  }

  mayDrop(number: number, by: string, time: number): boolean {
    const proposal = this.proposals.get(number);
    if (proposal === undefined) return false;
    // Whoever could make it has a say in it.
    return proposal.by === by || this.owner === by || this.refusal(Change.of(proposal, by, time, this.number + 1), true) === null;
  }

  // When whoever proposed it may agree to it by themselves. null for anyone but
  // the owner.
  aloneFrom(number: number): number | null {
    const proposal = this.proposals.get(number);
    if (proposal?.by !== this.owner || this.second === null) return null;
    return proposal.time + this.second.hours * HOUR;
  }

  // When it can't be agreed to, or taken, any more.
  ends({ time }: Proposal | Offer): number {
    return time + LASTS;
  }

  // Why a change wouldn't be taken, leaving this one as it is.
  private refusal(change: Change, agreed: boolean): Refusal | null {
    try {
      this.copy().apply(change, agreed);
      return null;
    } catch (error) {
      if (error instanceof Refused) return error.why;
      throw error;
    }
  }

  private checkAgreed(number: number, by: string, time: number, as: number): Proposal {
    const proposal = this.proposals.get(number);
    if (proposal === undefined || time >= this.ends(proposal)) throw new Refused("unfit");
    const alone = this.aloneFrom(number);
    if (by === proposal.by && (alone === null || time < alone)) throw new Refused("not allowed");
    // Both could have made it by themselves.
    for (const who of [by, proposal.by]) {
      const why = this.refusal(Change.of(proposal, who, time, as), true);
      if (why !== null) throw new Refused(why);
    }
    return proposal;
  }

  // Keeps a change that somebody else has to agree to. It's one that its author
  // could make if it didn't take that.
  private propose(change: Change): void {
    const proposal = { by: change.by, time: change.time, kind: change.get("what"), fields: change.proposed() };
    const why = this.refusal(Change.of(proposal, change.by, change.time, change.number), false);
    if (why !== "second person") throw new Refused(why ?? "unfit");
    this.proposals.set(change.number, proposal);
  }

  private agree(change: Change): void {
    const number = change.proposal();
    const proposal = this.checkAgreed(number, change.by, change.time, change.number);
    this.proposals.delete(number);
    this.apply(Change.of(proposal, proposal.by, change.time, change.number), true);
  }

  private drop(change: Change): void {
    const number = change.proposal();
    if (!this.proposals.has(number)) throw new Refused("unfit");
    if (!this.mayDrop(number, change.by, change.time)) throw new Refused("not allowed");
    this.proposals.delete(number);
  }

  // The machines that any of it reaches.
  private count(reached: (machine: Place) => boolean): number {
    return [...this.machines.keys()].filter((id) => reached(`machine:${id}`)).length;
  }

  // Whether giving these permissions on so many machines takes a second person.
  private isLarge(given: Permissions, machines: () => number): boolean {
    return this.second !== null && (DECIDES.some((one) => given.has(one)) || machines() >= this.second.machines);
  }

  // The same for a group that was `before`, for those in it.
  private grows(id: string, before: Group | undefined, { permissions, covers }: Given): boolean {
    if (before === undefined || before.people.size === 0) return false;
    const more = new Permissions(new Set(permissions.list().filter((one) => !before.permissions.has(one))));
    const isNew = (place: Place): boolean => !this.reaches(id, before.covers, place);
    const farther = [...covers].some(isNew);
    const all = more.list().length > 0;
    if (!all && !farther) return false;
    return this.isLarge(farther ? permissions : more, () =>
      this.count((machine) => this.reaches(id, covers, machine) && (all || isNew(machine))),
    );
  }

  private needs(change: Change, permission: string, place: Place): void {
    if (!this.permissions(change.by, place, change.time).has(permission)) throw new Refused("not allowed");
  }

  // Whether `by` may give access, or take it: they have all that it is,
  // everywhere it reaches. Given, it doesn't outlast theirs: null for good. The
  // group's id is null for one that's new.
  gives(
    by: string,
    permission: string,
    id: string | null,
    groups: (Given | undefined)[],
    time: number,
    until: number | null,
  ): boolean {
    const given = groups.filter((group) => group !== undefined);
    return given
      .flatMap(({ covers }) => this.felt(id, covers))
      .every((place) => {
        const held = this.held(by, place, time, until);
        return held.has(permission) && given.every(({ permissions }) => held.includes(permissions));
      });
  }

  private mayGive(
    change: Change,
    permission: string,
    id: string,
    groups: (Given | undefined)[],
    until: number | null,
  ): void {
    if (!this.gives(change.by, permission, id, groups, change.time, until)) throw new Refused("not allowed");
  }

  // Before it's gone: groups let go of it, and end if that was all they had.
  private forget(place: Place): void {
    for (const [id, group] of this.groups) {
      if (!group.covers.has(place)) continue;
      const covers = new Set([...group.covers].filter((other) => other !== place));
      if (covers.size === 0) this.end(id);
      else this.groups.set(id, { ...group, covers });
    }
  }

  // Nowhere lets it in any more either: another by that id isn't it.
  private end(group: string): void {
    this.groups.delete(group);
    const without = (own: Own): Own => own && new Set([...own].filter((id) => id !== group));
    for (const [id, inner] of this.fleets) if (inner.own?.has(group)) this.fleets.set(id, { ...inner, own: without(inner.own) });
    for (const [id, machine] of this.machines) {
      if (machine.own?.has(group)) this.machines.set(id, { ...machine, own: without(machine.own) });
    }
  }

  // They're in no group any more, and what was shared with them is over.
  private leave(person: string): void {
    for (const [id, group] of this.groups) {
      if (!group.people.has(person)) continue;
      if (group.name === null) this.end(id);
      else this.groups.set(id, { ...group, people: new Map([...group.people].filter(([key]) => key !== person)) });
    }
  }

  // One that people are put in, and not a share.
  private group(id: string): Group {
    const group = this.groups.get(id);
    if (group === undefined || group.name === null) throw new Refused("unfit");
    return group;
  }

  // `agreed` when a second person did; otherwise a change that takes one is
  // refused, if nothing else is wrong with it.
  private apply(change: Change, agreed: boolean): void {
    this.make(change, agreed, (large) => {
      if (large && !agreed) throw new Refused("second person");
    });
    // A proposal about what is different now isn't what its author meant.
    const [changed] = subjects(change.kind, (name) => change.get(name));
    for (const [number, { kind, fields }] of this.proposals) {
      if (changed !== undefined && subjects(kind, (name) => fields.get(name) ?? "").includes(changed)) this.proposals.delete(number);
    }
  }

  private make(change: Change, agreed: boolean, alone: (large: boolean) => void): void {
    const unfit = (when: boolean): void => {
      if (when) throw new Refused("unfit");
    };
    const asks = this.second !== null;
    switch (change.kind) {
      case "add-fleet": {
        change.hasOnly("id", "name", "parent");
        const [id, name, parent] = [change.id("id"), change.text("name"), change.id("parent")];
        unfit(this.fleets.has(id) || !this.fleets.has(parent));
        this.needs(change, "fleets.create", `fleet:${parent}`);
        this.fleets.set(id, { name, parent, settings: new Map(), own: null });
        return;
      }
      case "rename-fleet": {
        change.hasOnly("id", "name");
        const [id, name] = [change.id("id"), change.text("name")];
        const fleet = this.fleets.get(id);
        if (fleet === undefined) throw new Refused("unfit");
        this.needs(change, "fleets.create", `fleet:${fleet.parent ?? id}`);
        this.fleets.set(id, { ...fleet, name });
        return;
      }
      case "remove-fleet": {
        change.hasOnly("id");
        const id = change.id("id");
        const used =
          [...this.fleets.values()].some(({ parent }) => parent === id) ||
          [...this.machines.values()].some(({ fleet }) => fleet === id);
        unfit(id === this.id || used || !this.fleets.has(id));
        this.needs(change, "fleets.remove", `fleet:${id}`);
        this.forget(`fleet:${id}`);
        for (const [key, { into }] of this.keys) if (into === id) this.keys.delete(key);
        this.fleets.delete(id);
        return;
      }
      case "settings": {
        change.hasOnly("id", "settings");
        const [id, settings] = [change.id("id"), readSettings(change.get("settings"))];
        const fleet = this.fleets.get(id);
        if (settings === null) throw new Refused("malformed");
        if (fleet === undefined) throw new Refused("unfit");
        this.needs(change, "config.change", `fleet:${id}`);
        if (loosens(settings, fleet.settings)) {
          this.needs(change, "config.loosen", `fleet:${id}`);
          alone(asks);
        }
        this.fleets.set(id, { ...fleet, settings });
        return;
      }
      case "own": {
        change.hasOnly("place", "on", "kept");
        const [place] = change.list("place", isPlace);
        const [on, kept] = [change.get("on"), new Set(change.list("kept", (id): id is string => isId(id)))];
        if (place === undefined || place !== change.get("place") || !(on === "1" || (on === "0" && kept.size === 0))) {
          throw new Refused("malformed");
        }
        const [before, own] = [this.own(place), on === "1" ? kept : null];
        if (before === null || isSameOwn(before.own, own)) throw new Refused("unfit");
        for (const id of kept) this.group(id);
        this.needs(change, "access.own", `fleet:${before.above}`);
        const after = this.withOwn(place, own);
        let large = false;
        for (const [id, group] of this.groups) {
          const { covers, permissions, people } = group;
          const now = after.reaches(id, covers, place);
          if (now === this.reaches(id, covers, place)) continue;
          if (!this.mayKeepOut(change.by, group, before.above, change.time, now ? null : change.time)) {
            throw new Refused("not allowed");
          }
          const isNew = (machine: Place): boolean => after.reaches(id, covers, machine) && !this.reaches(id, covers, machine);
          large ||= now && people.size > 0 && this.isLarge(permissions, () => this.count(isNew));
        }
        alone(large);
        for (const [id, inner] of after.fleets) this.fleets.set(id, inner);
        for (const [id, machine] of after.machines) this.machines.set(id, machine);
        return;
      }
      case "add-machine": {
        change.hasOnly("id", "key", "into");
        const [id, key, fleet] = [change.id("id"), change.key("key"), change.id("into")];
        unfit(this.machines.has(id) || !this.fleets.has(fleet));
        if (!this.permissions(change.by, `fleet:${fleet}`, change.time).has("machines.add")) {
          const found = [...this.keys].find(([, { key: half }]) => half === change.by);
          if (found === undefined || found[1].into !== fleet || !this.works(found[1], change.time)) throw new Refused("not allowed");
          this.keys.set(found[0], { ...found[1], used: found[1].used + 1 });
        }
        this.machines.set(id, { key, fleet, own: null });
        return;
      }
      case "add-key": {
        change.hasOnly("id", "name", "key", "into", "machines", "until");
        const [id, name, key, into] = [change.id("id"), change.text("name"), change.key("key"), change.id("into")];
        const [machines, until] = [whole(change.get("machines")), whole(change.get("until"))];
        if (machines === null || machines === 0 || until === null) throw new Refused("malformed");
        const taken = this.keys.has(id) || [...this.keys.values()].some(({ key: other }) => other === key);
        unfit(until <= change.time || !this.fleets.has(into) || taken);
        this.needs(change, "machines.add", `fleet:${into}`);
        this.keys.set(id, { name, key, into, by: change.by, machines, used: 0, until });
        return;
      }
      case "remove-key": {
        change.hasOnly("id");
        const id = change.id("id");
        const key = this.keys.get(id);
        if (key === undefined) throw new Refused("unfit");
        this.needs(change, "machines.add", `fleet:${key.into}`);
        this.keys.delete(id);
        return;
      }
      case "move-machine": {
        change.hasOnly("id", "into");
        const [id, fleet] = [change.id("id"), change.id("into")];
        const machine = this.machines.get(id);
        if (machine === undefined || machine.fleet === fleet || !this.fleets.has(fleet)) throw new Refused("unfit");
        const [here, there]: [Place, Place] = [`machine:${id}`, `fleet:${fleet}`];
        this.needs(change, "machines.move", here);
        this.needs(change, "machines.move", there);
        // Those it's new to get no more from this than whoever moves it has
        // there.
        const held = this.permissions(change.by, there, change.time);
        for (const [group, { covers, permissions }] of this.groups) {
          const isNew =
            !keepsOut(machine.own, group) && this.reaches(group, covers, there) && !this.reaches(group, covers, here);
          if (isNew && !held.includes(permissions)) throw new Refused("not allowed");
        }
        if (loosens(this.settings(fleet), this.settings(machine.fleet))) {
          this.needs(change, "config.loosen", here);
          alone(asks);
        }
        this.machines.set(id, { ...machine, fleet });
        return;
      }
      case "remove-machine": {
        change.hasOnly("id");
        const id = change.id("id");
        unfit(!this.machines.has(id));
        this.needs(change, "machines.remove", `machine:${id}`);
        this.forget(`machine:${id}`);
        this.machines.delete(id);
        return;
      }
      case "group": {
        change.hasOnly("id", "name", "permissions", "covers");
        const [id, name, permissions] = [change.id("id"), change.text("name"), change.permissions()];
        const covers = new Set(change.list("covers", isPlace));
        const before = this.groups.get(id);
        unfit(covers.size === 0 || ![...covers].every((place) => this.has(place)) || before?.name === null);
        this.mayGive(change, "access.groups", id, [before, { permissions, covers }], null);
        alone(this.grows(id, before, { permissions, covers }));
        this.groups.set(id, { name, once: null, permissions, covers, people: before?.people ?? new Map<string, Member>() });
        return;
      }
      case "remove-group": {
        change.hasOnly("id");
        const id = change.id("id");
        const group = this.groups.get(id);
        if (group === undefined) throw new Refused("unfit");
        this.mayGive(change, group.name === null ? "access.share" : "access.groups", id, [group], change.time);
        this.end(id);
        return;
      }
      case "put": {
        change.hasOnly("group", "person", "address", "from", "until");
        const [id, person, member] = [change.id("group"), change.key("person"), change.member()];
        const group = this.group(id);
        this.mayGive(change, "access.people", id, [group], member.until);
        if (!lastsAsLongAs(group.people.get(person), member)) {
          alone(this.isLarge(group.permissions, () => this.count((machine) => this.reaches(id, group.covers, machine))));
        }
        this.groups.set(id, { ...group, people: new Map(group.people).set(person, member) });
        return;
      }
      case "take": {
        change.hasOnly("group", "person");
        const [id, person] = [change.id("group"), change.key("person")];
        const group = this.group(id);
        unfit(!group.people.has(person));
        this.mayGive(change, "access.people", id, [group], change.time);
        this.groups.set(id, { ...group, people: new Map([...group.people].filter(([key]) => key !== person)) });
        return;
      }
      case "share": {
        change.hasOnly("id", "machine", "key", "person", "address", "permissions", "from", "until", "once");
        const [id, machine, person] = [change.id("id"), change.id("machine"), change.key("person")];
        const [member, permissions, once] = [change.member(), change.permissions(), change.get("once")];
        if (once !== "0" && once !== "1") throw new Refused("malformed");
        const before = this.groups.get(id);
        unfit(this.machines.get(machine)?.key !== change.key("key") || (before !== undefined && before.name !== null));
        const covers = new Set<Place>([`machine:${machine}`]);
        this.mayGive(change, "access.share", id, [before, { permissions, covers }], member.until);
        const had =
          before !== undefined &&
          before.once === null &&
          before.covers.has(`machine:${machine}`) &&
          before.permissions.includes(permissions) &&
          lastsAsLongAs(before.people.get(person), member);
        if (!had) alone(this.isLarge(permissions, () => 1));
        const people = new Map([[person, member]]);
        this.groups.set(id, { name: null, once: once === "1" ? change.number : null, permissions, covers, people });
        return;
      }
      case "second-person": {
        change.hasOnly("machines", "hours");
        const [before, second] = [this.second, change.secondPerson()];
        // For whoever may do everything there is, everywhere.
        this.needs(change, "*", `fleet:${this.id}`);
        alone(before !== null && (second === null || second.machines > before.machines || second.hours < before.hours));
        this.second = second;
        if (second === null) this.proposals.clear();
        return;
      }
      case "offer": {
        change.hasOnly("person", "address", "stays");
        const [to, address] = [change.key("person"), change.text("address")];
        const stays = change.get("stays") === "" ? null : change.id("stays");
        unfit(to === this.owner || (stays !== null && this.groups.has(stays)));
        // Nobody else holds it out, but whoever may do everything can be the
        // second person, or stop it.
        if (change.by !== this.owner) {
          if (!agreed) throw new Refused("not allowed");
          this.needs(change, "*", `fleet:${this.id}`);
        }
        alone(asks);
        this.offer = { to, address, stays, time: change.time };
        return;
      }
      case "end-offer":
        change.hasOnly();
        unfit(this.offer === null);
        if (this.offer?.to !== change.by) this.needs(change, "*", `fleet:${this.id}`);
        this.offer = null;
        return;
      case "take-over": {
        change.hasOnly();
        const offer = this.offer;
        if (offer === null || change.time >= this.ends(offer)) throw new Refused("unfit");
        const { to, address, stays } = offer;
        if (to !== change.by) throw new Refused("not allowed");
        unfit(stays !== null && this.groups.has(stays));
        const [before, was] = [this.owner, { address: this.ownerAddress, from: null, until: null }];
        this.leave(to);
        this.leave(before);
        for (const [number, { by }] of this.proposals) if (by === before) this.proposals.delete(number);
        [this.offer, this.owner, this.ownerAddress] = [null, to, address];
        if (stays !== null) {
          this.groups.set(stays, {
            name: "Administrators",
            once: null,
            permissions: new Permissions(new Set(["*", "*@any", "*@system"])),
            covers: new Set<Place>([`fleet:${this.id}`]),
            people: new Map([[before, was]]),
          });
        }
        return;
      }
      case "create":
      case "propose":
      case "agree":
      case "drop":
        throw new Refused("unfit");
      default:
        throw new Refused("unknown");
    }
  }
}

// What a change makes different, and for a proposal also what else it was made
// for: being put in a group is about what the group is, too.
function subjects(kind: string, get: (name: string) => string): string[] {
  switch (kind) {
    case "settings":
      return [`settings ${get("id")}`];
    case "own":
      return [`own ${get("place")}`];
    case "move-machine":
    case "remove-machine":
      return [`machine ${get("id")}`];
    case "group":
    case "remove-group":
    case "share":
      return [`group ${get("id")}`];
    case "put":
    case "take":
      return [`member ${get("group")} ${get("person")}`, `group ${get("group")}`];
    case "second-person":
      return [kind];
    case "offer":
    case "end-offer":
    case "take-over":
      return ["owner"];
    default:
      return [];
  }
}

function isSameOwn(one: Own, other: Own): boolean {
  if (one === null || other === null) return one === other;
  return one.size === other.size && [...one].every((id) => other.has(id));
}

function lastsAsLongAs(had: Member | undefined, member: Member): boolean {
  if (had === undefined) return false;
  const starts = had.from === null || (member.from !== null && had.from <= member.from);
  return starts && (had.until === null || (member.until !== null && had.until >= member.until));
}

// The first change of a new top fleet, to sign as `owner`. `id` is made up.
export function createFleet(id: string, owner: string, address: string, name: string, now: number): string {
  return write(id, 1, "-", owner, now, "create", [
    ["name", name],
    ["address", address],
  ]);
}

function write(
  fleet: string,
  number: number,
  previous: string,
  by: string,
  time: number,
  kind: string,
  fields: [string, string][],
): string {
  return statement(CONTEXT, [
    ["fleet", fleet],
    ["number", String(number)],
    ["previous", previous],
    ["by", by],
    ["time", String(time)],
    ["change", kind],
    ...fields,
  ]);
}

// One whose author did sign it. Whether they may is another matter.
class Change {
  private constructor(
    private readonly fields: Map<string, string>,
    readonly hash: string,
    readonly fleet: string,
    readonly number: number,
    readonly previous: string,
    readonly by: string,
    readonly time: number,
    readonly kind: string,
    // How many of the fields are in every change.
    private readonly common = COMMON,
  ) {}

  // A proposed one, as if `by` made it.
  static of({ kind, fields }: Proposal, by: string, time: number, number: number): Change {
    return new Change(new Map(fields), "", "", number, "", by, time, kind, 0);
  }

  static async read({ statement: text, signature }: SignedStatement): Promise<Change> {
    const malformed = new Refused("malformed");
    const bytes = utf8(text);
    if (bytes.length > MAX_STATEMENT) throw malformed;
    const fields = parseStatement(text, CONTEXT);
    const get = (name: string): string => {
      const value = fields?.get(name);
      if (value === undefined) throw malformed;
      return value;
    };
    if (fields === null) throw malformed;
    const [fleet, by, number, time] = [get("fleet"), get("by"), whole(get("number")), whole(get("time"))];
    const [previous, kind] = [get("previous"), get("change")];
    if (number === null || time === null || !isId(fleet)) throw malformed;
    const key = publicKey(by);
    if (key === null) throw malformed;
    if (!(await verify(key, text, decoded(signature) ?? new Uint8Array(0)))) throw new Refused("signature");
    return new Change(fields, toBase64(await sha256(bytes)), fleet, number, previous, by, time, kind);
  }

  // Something more may matter, to a newer Hawk.
  hasOnly(...names: string[]): void {
    const all = names.every((name) => this.fields.has(name));
    if (!all || this.fields.size !== this.common + names.length) throw new Refused("malformed");
  }

  get(name: string): string {
    return this.fields.get(name) ?? "";
  }

  // What a proposed change needs.
  proposed(): Map<string, string> {
    const common = ["fleet", "number", "previous", "by", "time", "change", "what"];
    return new Map([...this.fields].filter(([name]) => !common.includes(name)));
  }

  // The number of the one it's about.
  proposal(): number {
    this.hasOnly("proposal");
    const number = whole(this.get("proposal"));
    if (number === null) throw new Refused("malformed");
    return number;
  }

  secondPerson(): SecondPerson | null {
    const [machines, hours] = [this.get("machines"), this.get("hours")];
    if (machines === "-" && hours === "-") return null;
    const [many, wait] = [whole(machines), whole(hours)];
    if (many === null || many < 1 || wait === null || wait < 1 || wait > 168) throw new Refused("malformed");
    return { machines: many, hours: wait };
  }

  private only(name: string, good: (text: string) => boolean): string {
    const value = this.get(name);
    if (!good(value)) throw new Refused("malformed");
    return value;
  }

  id(name: string): string {
    return this.only(name, isId);
  }

  text(name: string): string {
    return this.only(name, isText);
  }

  key(name: string): string {
    return this.only(name, (text) => publicKey(text) !== null);
  }

  list<T extends string>(name: string, good: (text: string) => text is T): T[] {
    const value = this.get(name);
    const items = value === "" ? [] : value.split(",");
    if (!items.every(good)) throw new Refused("malformed");
    return items;
  }

  permissions(): Permissions {
    return new Permissions(new Set(this.list("permissions", isPermission)));
  }

  member(): Member {
    const time = (name: string): number | null => {
      const value = this.get(name);
      if (value === "-") return null;
      const at = whole(value);
      if (at === null) throw new Refused("malformed");
      return at;
    };
    return { address: this.text("address"), from: time("from"), until: time("until") };
  }
}

// Written the one way there is.
const whole = (text: string): number | null => (/^(0|[1-9][0-9]{0,14})$/.test(text) ? Number(text) : null);
const isId = (text: string): boolean => /^[A-Za-z0-9_-]{1,64}$/.test(text);
const isPlace = (text: string): text is Place => /^(fleet|machine):[A-Za-z0-9_-]{1,64}$/.test(text);

// For people to read: a name or an address.
function isText(text: string): boolean {
  const { length } = utf8(text);
  return length >= 1 && length <= 200 && !/[\x00-\x1f\x7f]/.test(text);
}

function isPermission(text: string): text is string {
  const parts = /^(?:\*|[a-z-]+(?:\.[a-z-]+)*)(?:@[a-z-]+(?::([^]*))?)?$/.exec(text);
  return parts !== null && utf8(text).length <= 300 && (parts[1] === undefined || isText(parts[1]));
}

function decoded(text: string): Uint8Array<ArrayBuffer> | null {
  try {
    const bytes = fromBase64(text);
    return toBase64(bytes) === text ? bytes : null;
  } catch {
    return null;
  }
}

// Only as it would be written here: two ways to write a key would be two people.
function publicKey(text: string): Uint8Array<ArrayBuffer> | null {
  const key = decoded(text);
  return key !== null && isPublicKey(key) ? key : null;
}
