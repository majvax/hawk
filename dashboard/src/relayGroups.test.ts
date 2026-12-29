import { expect, test } from "bun:test";

import { mayOnRelay, tick } from "./relayGroups.js";

const one = (id: string, needs: string | null = null) => ({ id, part: "Accounts", label: id, needs });
const ALL = [one("accounts.see"), one("accounts.invite"), one("accounts.disable", "accounts.see")];

test("ticking one brings what it needs, and takes it along", () => {
  expect(tick(ALL, [], "accounts.disable", true)).toEqual(["accounts.disable", "accounts.see"]);
  expect(tick(ALL, ["accounts.invite", "accounts.disable", "accounts.see"], "accounts.see", false)).toEqual(["accounts.invite"]);
  expect(tick(ALL, ["accounts.disable", "accounts.see"], "accounts.disable", false)).toEqual(["accounts.see"]);
});

test("everything is all of it", () => {
  expect(mayOnRelay({ relay: ["*"] }, "accounts.see")).toBe(true);
  expect(mayOnRelay({ relay: ["accounts.invite"] }, "accounts.see")).toBe(false);
  expect(mayOnRelay({ relay: ["accounts.invite"] }, "*")).toBe(false);
});
