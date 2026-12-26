import { describe, expect, test } from "bun:test";

import { type AlertWay, type MachineRules, silentRules, toggled, withKnownWays } from "./machineAlerts.js";

const rule = (enabled: boolean, tell: string[]) => ({ enabled, limit: 90, seconds: 10, tell });
const rules: MachineRules = {
  cpu: rule(true, ["phone", "gone"]),
  memory: rule(true, []),
  disk: rule(false, []),
  temperature: rule(false, ["gone"]),
  discreet: ["gone", "phone"],
  over: true,
};
const way: AlertWay = { id: "phone", kind: "ntfy", name: "Phone", host: "ntfy.sh", lastAt: null, lastError: null };

describe("alerts decided on the machine", () => {
  test("removed ways leave the rules", () => {
    const kept = withKnownWays(rules, [way]);
    expect(kept.cpu).toEqual(rule(true, ["phone"]));
    expect(kept.temperature.tell).toEqual([]);
    expect(kept.discreet).toEqual(["phone"]);
    expect(kept.over).toBe(true);
  });

  test("a rule that tells nobody is pointed out, one that's off isn't", () => {
    expect(silentRules(rules).map((field) => field.kind)).toEqual(["memory"]);
  });

  test("toggling a way never doubles it", () => {
    expect(toggled(["a"], "a", true)).toEqual(["a"]);
    expect(toggled(["a", "b"], "a", false)).toEqual(["b"]);
  });
});
