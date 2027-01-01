import { expect, test } from "bun:test";

import examples from "../../client/tests/recommended.json";
import { CHOICES, PROFILES, type Said, looser, profileNamed, profileOf, recommended, settingsOf, stricter } from "./recommended.js";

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

test("the profiles are as setup and the machines have them", () => {
  expect(PROFILES as unknown).toEqual(examples.profiles);
});

for (const { name, profile, relay, settings } of examples.profileCases as unknown as { name: string; profile: string; relay: Said; settings: Said }[]) {
  test(`profile: ${name}`, () => {
    expect(settingsOf(profileNamed(profile)!, relay)).toEqual(settings);
    expect(profileOf(settings, relay)?.name).toBe(profile);
  });
}

test("settings of somebody's own are no profile's", () => {
  const own = { ...recommended({}), "files.enabled": "true" };
  expect(profileOf(own, {})).toBeUndefined();
  // As System says nothing without terminals, and a machine may not have all of them.
  expect(profileOf({ ...recommended({}), "shell.system": "true" }, {})?.name).toBe("recommended");
  expect(profileOf({ "shell.enabled": "true", "shell.system": "false", "files.enabled": "true" }, {})?.name).toBe("personal");
  expect(profileOf({}, {})).toBeUndefined();
});
