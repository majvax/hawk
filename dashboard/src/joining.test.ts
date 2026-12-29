import { expect, test } from "bun:test";

import { offer, whatNext } from "./joining.js";

test("offers an account where people can join", () => {
  expect(offer({ who: "invited", confirm: true })).toBeNull();
  expect(offer({ who: "approved", confirm: false })).toBe("Ask for an account");
  expect(offer({ who: "anyone", confirm: false })).toBe("Create an account");
});

test("says what has to happen before signing in", () => {
  const next = (confirm: boolean, approval: boolean): string => whatNext({ confirm, approval }, "kim@example.com").join(" ");
  expect(next(true, false)).toContain("a link to kim@example.com");
  expect(next(true, false)).not.toContain("approve");
  expect(next(true, true)).toContain("Then whoever runs this relay has to approve your account. You'll get an email");
  // Without a mail server there's no email to wait for.
  expect(next(false, true)).toContain("Whoever runs this relay has to approve your account. Sign in later");
  // An address that has an account gets the same answer.
  expect(next(false, true)).toContain("already had an account");
});
