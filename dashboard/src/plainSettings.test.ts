import { describe, expect, test } from "bun:test";

import { type MachineRules, rulesText } from "./analytics/machineAlerts.js";
import { type ConfigSetting, type SettingValue, parseConfig } from "./machineConfig.js";
import { ALLOWS, DECIDES, UPDATES, advancedOf, decidedBy, fromText, optionsOf, shownOf, warningOf } from "./plainSettings.js";

const setting = (key: string, value: SettingValue, more: object = {}): ConfigSetting =>
  parseConfig({
    version: "1",
    settings: [
      { key, type: typeof value === "boolean" ? "boolean" : typeof value === "number" ? "integer" : "choice", value, default: value, locked: false, ...more },
    ],
  })!.settings[0]!;

const shell = (on: boolean, more: object = {}): ConfigSetting => setting("shell.enabled", on, more);
const system = setting("shell.system", false);
const clipboard = setting("clipboard.mode", "pull", { choices: ["off", "pull", "sync"] });
const policy = setting("update.policy", "notify", { choices: ["auto", "notify", "off"], refused: ["auto"] });
const waits = setting("remote.loosen", "wait", { choices: ["auto", "wait", "machine"], refused: ["auto"] });
const quality = setting("stream.quality", "auto", { choices: ["auto", "low"] });
const keys = (rows: ReturnType<typeof shownOf>): string[] => rows.map(([{ key }]) => key);

describe("the few that matter", () => {
  test("only those the machine has, and as System only where there are terminals", () => {
    const all = [clipboard, quality, shell(false), system];
    expect(keys(shownOf(ALLOWS, all, {}))).toEqual(["shell.enabled", "clipboard.mode"]);
    expect(keys(shownOf(ALLOWS, all, { "shell.enabled": true }))).toEqual(["shell.enabled", "shell.system", "clipboard.mode"]);
    expect(shownOf(UPDATES, all, {})).toEqual([]);
    expect(advancedOf(all)).toEqual([quality]);
  });

  test("each value by its name, with those it doesn't know and those that can't be picked", () => {
    const [plain] = UPDATES;
    expect(optionsOf(plain!, policy).map(({ name, refused }) => [name, refused])).toEqual([
      ["By themselves", true],
      ["When you say so", false],
      ["Never", false],
    ]);
    const screens = ALLOWS.find(({ key }) => key === "displays.shareable")!;
    const odd = setting("displays.shareable", "", { choices: ["all", "primary", "none"] });
    expect(optionsOf(screens, odd).map(({ name }) => name)).toEqual(["All of them", "Only the main one", "none", "Not set"]);
    expect(optionsOf(ALLOWS[0]!, shell(true, { refused: [false] })).map(({ refused }) => refused)).toEqual([false, true]);
    expect([fromText(system, "true"), fromText(clipboard, "off")]).toEqual([true, "off"]);
  });
});

describe("what's to say of one", () => {
  test("who decides it", () => {
    const by = (one: ConfigSetting, others: ConfigSetting[] = [], writable = true): string | null =>
      decidedBy([one, ...others], one, writable);
    expect(by(shell(false, { fleet: "Paris" }))).toBe("Set by Paris");
    expect(by(shell(false, { locked: true }))).toContain("can change it");
    expect(by(shell(false, { refused: [true] }))).toBe("Only someone at the machine can turn it on");
    expect(by(shell(false, { refused: [true] }), [waits])).toContain("Its fleet");
    expect(by(shell(false, { refused: [true] }), [], false)).toBeNull();
    expect(by(clipboard)).toBeNull();
  });

  test("where it lets people do more than is recommended, as it's drafted", () => {
    const warn = (one: ConfigSetting, draft: Record<string, SettingValue> = {}, relay: Record<string, string> = {}): string | null =>
      warningOf([one], one, draft, relay);
    expect(warn(shell(false))).toBeNull();
    expect(warn(shell(false), { "shell.enabled": true })).toContain("Hawk recommends “Off”.");
    expect(warn(shell(true), { "shell.enabled": false })).toBeNull();
    expect(warn(shell(true, { fleet: "Paris" }))).toBeNull();
    expect(warn(clipboard)).toBeNull();
    expect(warn(clipboard, {}, { "clipboard.mode": "off" })).toContain("Your relay recommends “Off”.");
    // Only someone there could turn it back on.
    expect(warn(shell(true, { refused: [true] }), { "shell.enabled": false })).toBe("From here you can't set it back to “On”.");
    expect(warn(waits, { "remote.loosen": "machine" })).toBeNull();
  });

  test("every one has a name for what it recommends", () => {
    for (const { values, label } of [...ALLOWS, ...DECIDES, ...UPDATES]) {
      expect([label, values.every(([, name]) => name !== "")]).toEqual([label, true]);
    }
  });
});

test("what the alerts tell of, in a line", () => {
  const rule = (enabled: boolean, limit: number, tell: string[] = ["a"]) => ({ enabled, limit, seconds: 60, tell });
  const rules: MachineRules = {
    cpu: rule(true, 95, []),
    memory: rule(false, 90),
    disk: rule(true, 10),
    temperature: rule(true, 85),
    discreet: [],
    over: true,
  };
  const offline = { enabled: true, seconds: 300, tell: ["a"], over: true };
  expect(rulesText(offline, rules, true)).toBe("Offline for 5 min · A drive's free space under 10% · Temperature over 85 °C");
  expect(rulesText(null, rules, false)).toStartWith("CPU over 95% · ");
  expect(rulesText({ ...offline, enabled: false }, null, true)).toBe("");
});
