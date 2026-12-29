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

// "order": it doesn't follow the newest, somebody else's came first.
// "unknown": made by a newer Hawk. "unfit": about something that isn't there,
// or is already.
export type Refusal = "malformed" | "signature" | "order" | "unknown" | "unfit" | "not allowed";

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
}

export interface FleetMachine {
  // Its public key (base64), which whoever added it vouches for.
  key: string;
  fleet: string;
}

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

export type Given = Pick<Group, "permissions" | "covers">;

// A top fleet, as of its newest change.
export class Fleet {
  readonly fleets = new Map<string, Inner>();
  readonly machines = new Map<string, FleetMachine>();
  readonly groups = new Map<string, Group>();

  private constructor(
    readonly id: string,
    // The owner's public key (base64).
    readonly owner: string,
    readonly ownerAddress: string,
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
    fleet.fleets.set(change.fleet, { name, parent: null, settings: new Map() });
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
    return copy;
  }

  // Takes in the next change; nothing is different if it's refused.
  async add(signed: SignedStatement): Promise<void> {
    const change = await Change.read(signed);
    const follows = change.fleet === this.id && change.number === this.number + 1 && change.previous === this.head;
    if (!follows || change.time < this.time) throw new Refused("order");
    this.apply(change);
    this.number = change.number;
    this.head = change.hash;
    this.time = change.time;
  }

  // What `person` (their key, base64) may do there at `time`.
  permissions(person: string, place: Place, time: number): Permissions {
    return this.held(person, place, time, time);
  }

  // The next change, to sign as `by`. `now` is in unix seconds.
  next(by: string, now: number, kind: string, fields: [string, string][]): string {
    return write(this.id, this.number + 1, this.head, by, Math.max(now, this.time), kind, fields);
  }

  // Those they have at `time`, and keep until `until` at least.
  private held(person: string, place: Place, time: number, until: number | null): Permissions {
    if (person === this.owner) return Permissions.everything;
    const held = new Set<string>();
    for (const { people, permissions, covers } of this.groups.values()) {
      const member = people.get(person);
      if (member === undefined || (member.from !== null && time < member.from)) continue;
      if (member.until !== null && (time >= member.until || until === null || until > member.until)) continue;
      if (this.reaches(covers, place)) for (const permission of permissions.list()) held.add(permission);
    }
    return new Permissions(held);
  }

  // Whether that's in what is covered.
  reaches(covers: ReadonlySet<Place>, place: Place): boolean {
    const id = place.slice(place.indexOf(":") + 1);
    let fleet: string | null | undefined = id;
    if (place.startsWith("machine:")) {
      const machine = this.machines.get(id);
      if (machine === undefined) return false;
      if (covers.has(place)) return true;
      fleet = machine.fleet;
    }
    while (typeof fleet === "string") {
      const inner = this.fleets.get(fleet);
      if (inner === undefined) return false;
      if (covers.has(`fleet:${fleet}`)) return true;
      fleet = inner.parent;
    }
    return false;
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

  private needs(change: Change, permission: string, place: Place): void {
    if (!this.permissions(change.by, place, change.time).has(permission)) throw new Refused("not allowed");
  }

  // Whether `by` may give access, or take it: they have all that it is,
  // everywhere it reaches. Given, it doesn't outlast theirs: null for good.
  gives(by: string, permission: string, groups: (Given | undefined)[], time: number, until: number | null): boolean {
    const given = groups.filter((group) => group !== undefined);
    return given
      .flatMap(({ covers }) => [...covers])
      .every((place) => {
        const held = this.held(by, place, time, until);
        return held.has(permission) && given.every(({ permissions }) => held.includes(permissions));
      });
  }

  private mayGive(change: Change, permission: string, groups: (Given | undefined)[], until: number | null): void {
    if (!this.gives(change.by, permission, groups, change.time, until)) throw new Refused("not allowed");
  }

  // Before it's gone: groups let go of it, and end if that was all they had.
  private forget(place: Place): void {
    for (const [id, group] of this.groups) {
      if (!group.covers.has(place)) continue;
      const covers = new Set([...group.covers].filter((other) => other !== place));
      if (covers.size === 0) this.groups.delete(id);
      else this.groups.set(id, { ...group, covers });
    }
  }

  // One that people are put in, and not a share.
  private group(id: string): Group {
    const group = this.groups.get(id);
    if (group === undefined || group.name === null) throw new Refused("unfit");
    return group;
  }

  private apply(change: Change): void {
    const unfit = (when: boolean): void => {
      if (when) throw new Refused("unfit");
    };
    switch (change.kind) {
      case "add-fleet": {
        change.hasOnly("id", "name", "parent");
        const [id, name, parent] = [change.id("id"), change.text("name"), change.id("parent")];
        unfit(this.fleets.has(id) || !this.fleets.has(parent));
        this.needs(change, "fleets.create", `fleet:${parent}`);
        this.fleets.set(id, { name, parent, settings: new Map() });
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
        if (loosens(settings, fleet.settings)) this.needs(change, "config.loosen", `fleet:${id}`);
        this.fleets.set(id, { ...fleet, settings });
        return;
      }
      case "add-machine": {
        change.hasOnly("id", "key", "into");
        const [id, key, fleet] = [change.id("id"), change.key("key"), change.id("into")];
        unfit(this.machines.has(id) || !this.fleets.has(fleet));
        this.needs(change, "machines.add", `fleet:${fleet}`);
        this.machines.set(id, { key, fleet });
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
        for (const { covers, permissions } of this.groups.values()) {
          const isNew = this.reaches(covers, there) && !this.reaches(covers, here);
          if (isNew && !held.includes(permissions)) throw new Refused("not allowed");
        }
        if (loosens(this.settings(fleet), this.settings(machine.fleet))) this.needs(change, "config.loosen", here);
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
        this.mayGive(change, "access.groups", [before, { permissions, covers }], null);
        this.groups.set(id, { name, once: null, permissions, covers, people: before?.people ?? new Map<string, Member>() });
        return;
      }
      case "remove-group": {
        change.hasOnly("id");
        const id = change.id("id");
        const group = this.groups.get(id);
        if (group === undefined) throw new Refused("unfit");
        this.mayGive(change, group.name === null ? "access.share" : "access.groups", [group], change.time);
        this.groups.delete(id);
        return;
      }
      case "put": {
        change.hasOnly("group", "person", "address", "from", "until");
        const [id, person, member] = [change.id("group"), change.key("person"), change.member()];
        const group = this.group(id);
        this.mayGive(change, "access.people", [group], member.until);
        this.groups.set(id, { ...group, people: new Map(group.people).set(person, member) });
        return;
      }
      case "take": {
        change.hasOnly("group", "person");
        const [id, person] = [change.id("group"), change.key("person")];
        const group = this.group(id);
        unfit(!group.people.has(person));
        this.mayGive(change, "access.people", [group], change.time);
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
        this.mayGive(change, "access.share", [before, { permissions, covers }], member.until);
        const people = new Map([[person, member]]);
        this.groups.set(id, { name: null, once: once === "1" ? change.number : null, permissions, covers, people });
        return;
      }
      case "create":
        throw new Refused("unfit");
      default:
        throw new Refused("unknown");
    }
  }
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
  ) {}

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
    if (!all || this.fields.size !== COMMON + names.length) throw new Refused("malformed");
  }

  get(name: string): string {
    return this.fields.get(name) ?? "";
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
