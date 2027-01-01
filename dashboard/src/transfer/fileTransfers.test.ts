import { expect, test } from "bun:test";
import { FILE_OP, FileManager } from "./fileTransfers.js";
import { SIGNED_IN, SIGN_IN } from "../signIn.js";
import { packFolder } from "./folders.js";

const NONE = new Uint8Array(0);
const PLACE = { x: 0.25, y: 0.5, display: "DISPLAY1" };

// The machine's side (agent/windows/service/files.cpp), which takes every file at
// once, and what it was asked.
function machine(places: boolean, takes = true) {
  const manager = new FileManager(() => {});
  const asked: { op: number; header: Record<string, unknown> }[] = [];
  const names = new Map<string, string>();
  const answer = (op: number, header: object): void => queueMicrotask(() => manager.handle(op, header, NONE));
  manager.attach((op, raw) => {
    const header = raw as Record<string, unknown>;
    asked.push({ op, header });
    const id = header.id as string;
    if (op === FILE_OP.list) {
      const accounts = [{ id: "user", name: "ana" }, { id: "account:web", name: "web" }];
      answer(FILE_OP.listing, { account: header.account, accounts, dir: "C:\\Drop", files: [], places });
    }
    if (op === FILE_OP.offer) {
      names.set(id, header.name as string);
      answer(FILE_OP.accepted, { id, offset: header.size });
      answer(FILE_OP.done, { id, name: names.get(id) });
    }
    if (op === FILE_OP.drop && (header.names as string[]).length > 0) {
      if (takes) answer(FILE_OP.dropped, { id });
      else answer(FILE_OP.error, { id, message: "something else is there now" });
    }
    return true;
  });
  manager.list();
  const sent = (op: number) => asked.filter((each) => each.op === op).map(({ header }) => header);
  return { manager, sent };
}

const settled = () => new Promise((resolve) => setTimeout(resolve, 20));
const files = (...names: string[]) => names.map((name) => new File([name], name));

test("files go together where they were let go, once all are there", async () => {
  const { manager, sent } = machine(true);
  await settled();
  manager.upload(files("a", "b", "c"), PLACE);
  // The machine looks at what's there right away.
  expect(sent(FILE_OP.aim)).toMatchObject([PLACE]);
  expect(sent(FILE_OP.drop)).toEqual([]);
  const cancelled = manager.snapshot()[2];
  if (cancelled !== undefined) manager.cancel(cancelled.id);
  await settled();
  expect(sent(FILE_OP.drop)).toEqual([{ id: sent(FILE_OP.aim)[0]?.id, names: ["a", "b"] }]);
  expect(manager.snapshot().map(({ placed }) => placed)).toEqual(["there", "there", null]);
});

test("the list is asked for again once a file is there", async () => {
  const { manager, sent } = machine(false);
  await settled();
  const before = sent(FILE_OP.list).length;
  manager.upload(files("a"));
  await settled();
  expect(sent(FILE_OP.list).length).toBe(before + 1);
});

test("files that can't go there stay in the drop folder", async () => {
  const { manager } = machine(true, false);
  await settled();
  manager.upload(files("a"), PLACE);
  await settled();
  expect(manager.snapshot()).toMatchObject([{ state: "done", placed: { not: "something else is there now" } }]);

  manager.upload(files("b"), PLACE);
  manager.attach(null);
  expect(manager.snapshot()[1]?.placed).toEqual({ not: "the connection dropped meanwhile" });
});

test("where files can't be let go, the machine just gets them", async () => {
  const { manager, sent } = machine(false);
  await settled();
  manager.upload(files("a"), PLACE);
  await settled();
  expect(sent(FILE_OP.aim)).toEqual([]);
  expect(manager.snapshot()).toMatchObject([{ state: "done", placed: null }]);
});

test("nothing waits for a drop that has no files left", async () => {
  const { manager, sent } = machine(true);
  await settled();
  manager.upload(files("a"), PLACE);
  manager.cancel(manager.snapshot()[0]?.id ?? "");
  await settled();
  expect(sent(FILE_OP.drop)).toMatchObject([{ names: [] }]);
});

// As the browser gives them, a few entries at a time.
type Tree = { [name: string]: Tree | string };
function entry(name: string, what: Tree | string): FileSystemEntry {
  if (typeof what === "string") {
    const file = (resolve: (file: File) => void) => resolve(new File([what], name));
    return { name, isDirectory: false, file } as unknown as FileSystemEntry;
  }
  const createReader = () => {
    const left = Object.entries(what).map(([name, inside]) => entry(name, inside));
    return { readEntries: (resolve: (some: FileSystemEntry[]) => void) => resolve(left.splice(0, 2)) };
  };
  return { name, isDirectory: true, createReader } as unknown as FileSystemEntry;
}
const packed = (tree: Tree) => packFolder(entry("Photos", tree) as FileSystemDirectoryEntry);

// As agent/windows/service/folder.cpp unpacks it.
async function unpack(pack: Blob): Promise<Record<string, string | null>> {
  const bytes = await pack.arrayBuffer();
  let at = 8 + Number(new DataView(bytes).getBigUint64(0, true));
  const index = JSON.parse(new TextDecoder().decode(bytes.slice(8, at))) as { path: string; size?: number }[];
  const found = index.map(({ path, size }): [string, string | null] => {
    if (size === undefined) return [path, null];
    at += size;
    return [path, new TextDecoder().decode(bytes.slice(at - size, at))];
  });
  expect(at).toBe(bytes.byteLength);
  return Object.fromEntries(found);
}

test("a folder is packed with everything in it", async () => {
  const pack = await packed({ "a.txt": "hello", b: "", c: "see", été: { deep: { "x.txt": "two" }, none: {} } });
  expect(await unpack(pack)).toEqual({
    "a.txt": "hello",
    b: "",
    c: "see",
    "été/deep/x.txt": "two",
    "été/none": null,
  });
  expect(await unpack(await packed({}))).toEqual({});
});

test("a folder goes where it was let go, like a file", async () => {
  const { manager, sent } = machine(true);
  await settled();
  manager.upload([...files("a"), { name: "Photos", pack: () => packed({ "x.txt": "two" }) }], PLACE);
  await settled();
  expect(sent(FILE_OP.offer).map(({ name, folder }) => [name, folder])).toEqual([
    ["a", undefined],
    ["Photos", true],
  ]);
  expect(sent(FILE_OP.drop)).toMatchObject([{ names: ["a", "Photos"] }]);
  expect(manager.snapshot()[1]).toMatchObject({ state: "done", placed: "there" });
});

test("everything about a file says whose folder it's in, whatever is shown since", async () => {
  const { manager, sent } = machine(true);
  manager.choose("account:web");
  await settled();
  expect(manager.listing).toMatchObject({ account: "account:web", problem: null, places: true });
  manager.upload(files("a"));
  manager.download({ name: "b", size: 1, modified: 0 }, { write: async () => {}, close: async () => {}, abort: () => {} });
  manager.choose("user");
  // The screen is the signed-in user's, whatever is shown.
  manager.upload(files("c"), PLACE, "user");
  await settled();
  expect(sent(FILE_OP.offer).map(({ name, account }) => [name, account])).toEqual([
    ["a", "account:web"],
    ["c", "user"],
  ]);
  expect(sent(FILE_OP.fetch)).toMatchObject([{ name: "b", account: "account:web" }]);
  expect(sent(FILE_OP.list).map(({ account }) => account)).toEqual(expect.arrayContaining(["user", "account:web"]));
});

test("a folder that can't be read says so", async () => {
  const { manager } = machine(true);
  await settled();
  manager.upload([{ name: "Photos", pack: () => Promise.reject(new Error("gone")) }]);
  await settled();
  expect(manager.snapshot()[0]).toMatchObject({ state: "failed", message: "couldn't read all of the folder" });
});

test("another account's files, with its password", async () => {
  const manager = new FileManager(() => {});
  const asked: [number, Record<string, unknown>, string][] = [];
  const attach = () =>
    manager.attach((op, header, data) => asked.push([op, header as Record<string, unknown>, new TextDecoder().decode(data)]) > 0);
  attach();
  const wrong = manager.signIn("account:Kim", "nope").catch((error: Error) => error.message);
  const right = manager.signIn("account:Kim", "secret");
  expect(asked.map(([op, header, data]) => [op, header.account, data])).toEqual([
    [SIGN_IN, "account:Kim", "nope"],
    [SIGN_IN, "account:Kim", "secret"],
  ]);
  const [first, second] = asked.map(([, header]) => header.id);
  manager.handle(SIGNED_IN, { id: second, account: "account:kim", problem: null }, NONE);
  manager.handle(SIGNED_IN, { id: first, account: "account:Kim", problem: "that's wrong" }, NONE);
  expect([await wrong, await right]).toEqual(["that's wrong", "account:kim"]);
  // Nobody is left waiting for a machine that's gone.
  const lost = manager.signIn("account:kim", "secret").catch((error: Error) => error.message);
  manager.attach(null);
  expect(await lost).toContain("dropped");
  expect(await manager.signIn("account:kim", "secret").catch((error: Error) => error.message)).toContain("isn't connected");
});
