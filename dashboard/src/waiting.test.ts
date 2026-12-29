import { expect, test } from "bun:test";
import type { Machine, WaitingChange } from "./protocol.js";
import { waitsOn, waitsText } from "./waiting.js";

const change = (number: number, more: Partial<WaitingChange> = {}): WaitingChange => ({
  number, until: 1000, by: "kim@example.com", people: ["ana@example.com"], settings: "", ...more,
});
const machine = (name: string, waiting?: WaitingChange[]): Machine => ({ name, waiting }) as Machine;

test("a change that many machines wait with is one", () => {
  const all = waitsOn([
    machine("a", [change(3), change(4)]),
    machine("b", [change(3, { until: 2000 })]),
    machine("c"),
    machine("d", [change(4, { until: null })]),
  ]);
  expect(all.map(({ change, machines }) => [change.number, change.until, machines.map(({ name }) => name).join()])).toEqual([
    [4, null, "a,d"],
    [3, 2000, "a,b"],
  ]);
});

test("it says what's new", () => {
  expect(waitsText(change(1))).toBe("ana@example.com may do more");
  expect(waitsText(change(1, { people: ["ana@example.com", "sam@example.com", "tom@example.com"] }))).toBe("ana@example.com and 2 others may do more");
  expect(waitsText(change(1, { settings: "+files.enabled=true,+shell.enabled=true" }))).toBe("ana@example.com may do more; Files on, Terminals on");
  expect(waitsText(change(1, { people: [], settings: "+shell.enabled=true" }))).toBe("Terminals on");
});
