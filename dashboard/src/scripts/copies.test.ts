import { afterEach, beforeEach, describe, expect, test } from "bun:test";

import { aesKey, fromBase64, seal, toBase64, utf8 } from "../security/crypto.js";

// copies.ts reaches relay.ts, which looks at `window` as it loads.
(globalThis as { window?: unknown }).window ??= globalThis;
const { Copies, boundTo, handKey } = await import("./copies.js");

const mine = await aesKey(new Uint8Array(32).fill(1));

// As a machine leaves one.
async function left(machine: string, run: string, output: string, storeKey = mine) {
  const handed = await handKey(storeKey, machine);
  const key = await aesKey(fromBase64(handed.key));
  const about = utf8(JSON.stringify({ id: run, name: "Backup", state: "done", code: 0, length: output.length }));
  return {
    row: { machine, run, key: handed.sealed, about: toBase64(await seal(key, about, boundTo(run, "about"))), size: 9 },
    output: toBase64(await seal(key, utf8(output), boundTo(run, "output"))),
  };
}

describe("copies of results", () => {
  const real = globalThis.fetch;
  let answer: (url: string) => Response;
  beforeEach(() => {
    globalThis.fetch = (async (url: string) => answer(String(url))) as unknown as typeof fetch;
  });
  afterEach(() => {
    globalThis.fetch = real;
  });

  test("only those that are what they say open", async () => {
    const one = await left("pc", "a", "all done");
    const other = await left("pc", "b", "?", await aesKey(new Uint8Array(32).fill(2)));
    const moved = { ...one.row, machine: "another" };
    const renamed = { ...one.row, run: "c" };
    answer = (url) =>
      Response.json(url.endsWith("/results") ? [one.row, other.row, moved, renamed] : { output: one.output });
    const copies = await new Copies(() => mine).load();
    expect(copies).toMatchObject([{ machineId: "pc", run: { id: "a", name: "Backup", code: 0 } }]);
    expect(new TextDecoder().decode(await copies[0]!.read())).toBe("all done");
    // Another run's output isn't taken for this one's.
    const swapped = await left("pc", "z", "not this one's");
    answer = () => Response.json({ output: swapped.output });
    await expect(copies[0]!.read()).rejects.toThrow();
  });

  test("machines are only handed a key when a copy can be kept and read", async () => {
    let asked = 0;
    answer = () => {
      asked += 1;
      return Response.json({ error: "not found" }, { status: 404 });
    };
    const old = new Copies(() => mine);
    expect(await old.hand("pc")).toBeNull();
    expect(await old.hand("pc")).toBeNull();
    expect(asked).toBe(1);
    expect(await new Copies(() => undefined).hand("pc")).toBeNull();
    answer = () => Response.json([]);
    const [first, second] = [await new Copies(() => mine).hand("pc"), await new Copies(() => mine).hand("pc")];
    expect(fromBase64(first!.key)).toHaveLength(32);
    expect(first!.key).not.toBe(second!.key);
  });
});
