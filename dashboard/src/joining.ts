// Who can have an account on this relay, and what still has to happen before
// one can sign in (relay/src/joining.rs). As app/lib/joining.dart.

export interface Joining {
  who: "invited" | "approved" | "anyone";
  confirm: boolean; // a link is sent, to be opened first
}

export interface Waits {
  confirm: boolean;
  approval: boolean;
}

// What the sign-in page offers someone without an account; null for nothing.
export function offer({ who }: Joining): string | null {
  if (who === "invited") return null;
  return who === "approved" ? "Ask for an account" : "Create an account";
}

// What happens next, a sentence each.
export function whatNext({ confirm, approval }: Waits, email: string): string[] {
  const next = [];
  if (confirm) next.push(`We sent a link to ${email}. Open it within 24 hours to confirm the address.`);
  if (approval) {
    next.push(`${confirm ? "Then whoever" : "Whoever"} runs this relay has to approve your account.`);
    next.push(confirm ? "You'll get an email when they have." : "Sign in later to see whether they have.");
  }
  next.push("If you already had an account with this address, nothing changed: sign in instead.");
  return next;
}
