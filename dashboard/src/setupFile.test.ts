import { expect, test } from "bun:test";

import { setupFile } from "./setupFile.js";

const enrollment = {
  code: "7K3QD-WX2MP-4HZ8R-QN1CV-B6T2J",
  expiresAt: 1800000000,
  relayPin: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
};

// setup/src/setup_file.rs reads exactly this: change both together.
test("writes what hawk-setup reads", () => {
  expect(setupFile(enrollment, "relay.example.com:8443")).toEqual({
    name: "hawk-setup-relay.example.com-8443.json",
    text: `{
  "hawkSetup": 1,
  "relay": "relay.example.com:8443",
  "pin": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
  "code": "7K3QD-WX2MP-4HZ8R-QN1CV-B6T2J",
  "expiresAt": 1800000000
}
`,
  });
});

test("and for many machines", () => {
  const key = { code: "hawk-key-1.f1.a-b_c.Dd", expiresAt: 1800000000, relayPin: null };
  expect(setupFile(key, "relay.example.com", { "remote.loosen": "auto" }).text).toBe(`{
  "hawkSetup": 1,
  "relay": "relay.example.com",
  "pin": null,
  "code": "hawk-key-1.f1.a-b_c.Dd",
  "expiresAt": 1800000000,
  "settings": {
    "remote.loosen": "auto"
  }
}
`);
});

test("an IPv6 relay still makes a file name", () => {
  expect(setupFile(enrollment, "[2001:db8::1]:8443").name).toBe("hawk-setup--2001-db8-1-8443.json");
});
