import { describe, expect, test } from "bun:test";

import { parseNetworks } from "./networks.js";

describe("networks", () => {
  test("are read however they're separated, once each", () => {
    expect(parseNetworks(" 203.0.113.9\r\n\n10.0.0.0/8, ::1 203.0.113.9,")).toEqual(["203.0.113.9", "10.0.0.0/8", "::1"]);
    expect(parseNetworks(" \n , ")).toEqual([]);
  });
});
