import { afterEach, beforeEach, describe, expect, test } from "bun:test";

import { aesKey } from "../security/crypto.js";
import type { Terms } from "./saved.js";

// saved.ts reaches relay.ts, which looks at `window` as it loads.
(globalThis as { window?: unknown }).window ??= globalThis;
const { loadSaved, newSavedId, sealSaved } = await import("./saved.js");

const terms = (name: string): Terms => ({ name, language: "shell", minutes: 10, account: "user", script: `echo ${name}\n` });

describe("saved scripts", () => {
  const real = globalThis.fetch;
  let answer: () => Response;
  beforeEach(() => {
    globalThis.fetch = (async () => answer()) as unknown as typeof fetch;
  });
  afterEach(() => {
    globalThis.fetch = real;
  });

  test("they're listed by name, apart from those that don't open", async () => {
    const key = await aesKey(new Uint8Array(32).fill(1));
    const other = await aesKey(new Uint8Array(32).fill(2));
    const rows = [
      { id: "z", version: 2, sealed: await sealSaved(key, "z", terms("backup"), 5) },
      { id: "a", version: 1, sealed: await sealSaved(key, "a", terms("Update"), 6) },
      { id: "b", version: 1, sealed: await sealSaved(other, "b", terms("Another key"), 7) },
      { id: "c", version: 4, sealed: await sealSaved(key, "a", terms("Passed off as another"), 8) },
      { id: "d", version: 1, sealed: "" },
    ];
    answer = () => Response.json(rows);
    const found = await loadSaved(key);
    expect(found?.saved).toEqual([
      { id: "z", version: 2, at: 5, ...terms("backup") },
      { id: "a", version: 1, at: 6, ...terms("Update") },
    ]);
    expect(found?.unreadable.map(({ id }) => id)).toEqual(["b", "c", "d"]);
    expect((await loadSaved(null))?.saved).toEqual([]);
  });

  test("an older relay keeps none, and other trouble is said", async () => {
    answer = () => Response.json({ error: "not found" }, { status: 404 });
    expect(await loadSaved(null)).toBeNull();
    answer = () => Response.json({ error: "internal error" }, { status: 500 });
    await expect(loadSaved(null)).rejects.toThrow("internal error");
  });

  test("ids are what the relay takes", () => {
    expect(newSavedId()).toMatch(/^[0-9a-f]{32}$/);
  });
});
