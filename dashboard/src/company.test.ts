import { expect, test } from "bun:test";

import { withSites } from "./company.js";

test("names the sites, or how many more there are", () => {
  expect(withSites([])).toBe("");
  expect(withSites(["Paris"])).toBe(", with Paris inside");
  expect(withSites(["Paris", "Lyon", "Lille", "Nice"])).toBe(", with Paris, Lyon, Lille and Nice inside");
  expect(withSites(["Paris", "Lyon", "Lille", "Nice", "Metz"])).toBe(", with Paris, Lyon, Lille and 2 more inside");
});
