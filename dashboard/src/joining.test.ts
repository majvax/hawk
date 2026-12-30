import { expect, test } from "bun:test";

import { type OperatorsSee, offer, operatorsSee, whatNext } from "./joining.js";

const operators: OperatorsSee = { machines: false, actions: false };

test("offers an account where people can join", () => {
  expect(offer({ who: "invited", confirm: true, operators })).toBeNull();
  expect(offer({ who: "approved", confirm: false, operators })).toBe("Ask for an account");
  expect(offer({ who: "anyone", confirm: false, operators })).toBe("Create an account");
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

test("says what those who run the relay see", () => {
  const nothing = operatorsSee(operators, false);
  expect(nothing.shown).toEqual(["Your email address, and when and from where you sign in", "How many machines you have"]);
  expect(nothing.rest).toStartWith("They aren't shown your machines' names or what's done on them, but whoever has the server could");

  const all = operatorsSee({ machines: true, actions: true }, false);
  expect(all.shown).toContain("The names of your machines, and which are online");
  expect(all.shown).toContain("What's done on your machines: who, when and from where");
  expect(all.rest).toBe("Nobody there can see what's on your screens, in your files or what you type.");

  expect(operatorsSee({ machines: true, actions: false }, false).rest).toStartWith("They aren't shown what's done on them,");
  // For one machine, only what's about it.
  expect(operatorsSee(operators, true).shown).toEqual([]);
  expect(operatorsSee(operators, true).rest).toContain("this machine's name or what's done on it,");
  expect(operatorsSee({ machines: false, actions: true }, true).shown).toEqual(["What's done on it: who, when and from where"]);
});
