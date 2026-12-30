import { expect, test } from "bun:test";

import example from "../../../client/tests/setup-key.json";
import { fromBase64 } from "./crypto.js";
import { keyText, makeSetupKey } from "./setupKey.js";

// As client/src/enrollment.rs and the Windows agent read it.
test("writes the key every machine reads", async () => {
  const key = Buffer.from(example.text.split(".").at(-1)!, "base64url");
  const made = await keyText(example.fleet, { statement: example.first }, fromBase64(example.key), new Uint8Array(key.subarray(64)));
  expect(made).toEqual({ text: example.text, publicKey: example.key });
});

test("each is another", async () => {
  const first = { statement: example.first, signature: "" };
  const [one, two] = [await makeSetupKey("f1", first), await makeSetupKey("f1", first)];
  expect(one.text).not.toBe(two.text);
  expect(one.text.length).toBe(example.text.length);
  expect(fromBase64(one.publicKey).length).toBe(65);
});
