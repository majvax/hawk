import { expect, test } from "bun:test";
import { FILE_OP, FileManager } from "./fileTransfers.js";

const NONE = new Uint8Array(0);
const PLACE = { x: 0.25, y: 0.5, display: "DISPLAY1" };

// The machine's side (machine/service/files.cpp), which takes every file at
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
    if (op === FILE_OP.list) answer(FILE_OP.listing, { dir: "C:\\Drop", files: [], places });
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

test("a machine from before that just gets the files", async () => {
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
