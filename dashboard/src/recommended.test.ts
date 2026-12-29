import { expect, test } from "bun:test";

import examples from "../../client/tests/recommended.json";
import { CHOICES, type Said, looser, recommended, stricter } from "./recommended.js";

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
