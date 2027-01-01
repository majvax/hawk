import { expect, test } from "bun:test";
import { SETS } from "../permissions.js";
import { told } from "./waits.js";

test("who gets what is said in words", () => {
  const control = SETS.find(({ name }) => name === "Can control")?.permissions ?? [];
  const [kim, lou, ...rest] = told({ people: { "kim@example.com": control.join(","), "lou@example.com": "*,*@*" }, settings: "" });
  expect(kim?.text).toBe("kim@example.com: Can control");
  expect(kim?.detail).toContain("Mouse and keyboard");
  expect(kim?.detail).not.toContain("screen.");
  expect(lou).toEqual({ text: "lou@example.com owns the fleet, and may do everything", detail: null });
  expect(rest).toEqual([]);
});

test("settings are, too", () => {
  expect(told({ people: {}, settings: "+files.enabled=true,+shell.enabled=true" })[0]?.text).toMatch(/Files on, Terminals on|Terminals on, Files on/);
});
