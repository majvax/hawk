import { expect, test } from "bun:test";

import examples from "../../client/tests/recommended.json";
import { CAN_BE_STRICTER, CHOICES, type Said, looser, recommended, recommending, stricter } from "./recommended.js";

test("the table is as setup and the machines have it", () => {
  expect(CHOICES as unknown).toEqual(examples.choices);
});

for (const { name, relay, counts, now, looser: found } of examples.cases as unknown as { name: string; relay: Said; counts: Said; now: Said; looser: unknown[] }[]) {
  test(`recommended: ${name}`, () => {
    expect(stricter(relay)).toEqual(counts);
    const all = looser({ ...recommended({}), ...now }, relay);
    expect(all.map(({ key, recommended, byRelay }) => [key, recommended, byRelay])).toEqual(found);
  });
}

test("a relay can only pick what's stricter", () => {
  expect(CAN_BE_STRICTER.map(({ key, values }) => [key, values.map(([value]) => value)])).toEqual([
    ["displays.shareable", ["primary"]],
    ["clipboard.mode", ["off"]],
    ["remote.access", ["wait", "accept"]],
  ]);
  const one = recommending({}, "remote.access", "wait");
  expect(recommending(one, "clipboard.mode", "off")).toEqual({ "remote.access": "wait", "clipboard.mode": "off" });
  expect(recommending(one, "remote.access", "auto")).toEqual({});
});
