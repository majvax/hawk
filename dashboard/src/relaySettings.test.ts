import { describe, expect, test } from "bun:test";

import { type RelaySetting, deletes, withAddress } from "./relaySettings.js";

const setting = (value: string, more: Partial<RelaySetting> = {}): RelaySetting => ({
  id: "keeping.activity",
  part: "Keeping",
  label: "Activity",
  hint: "",
  kind: { type: "number", least: 0, most: 36500, unit: "days", zero: "For ever" },
  value,
  shown: value,
  start: "90 days",
  changed: false,
  may: true,
  ...more,
});

describe("the relay's settings", () => {
  test("keeping less is asked twice, and 0 is for ever", () => {
    expect(deletes(setting("90"), "30")).toBe(true);
    expect(deletes(setting("0"), "3650")).toBe(true);
    expect(deletes(setting("90"), "0")).toBe(false);
    expect(deletes(setting("90"), "365")).toBe(false);
    const hours: RelaySetting["kind"] = { type: "number", least: 1, most: 8760, unit: "hours", zero: null };
    expect(deletes(setting("24", { kind: hours }), "6")).toBe(false);
    expect(deletes(setting("64", { part: "Limits" }), "1")).toBe(false);
  });

  test("an address goes on a list once", () => {
    expect(withAddress("", "192.0.2.7")).toBe("192.0.2.7");
    expect(withAddress("10.0.0.0/8,192.0.2.7", "192.0.2.7")).toBe("10.0.0.0/8, 192.0.2.7");
  });
});
