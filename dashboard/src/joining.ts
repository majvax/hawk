// Who can have an account on this relay, and what still has to happen before
// one can sign in (relay/src/joining.rs). As app/lib/joining.dart.

export interface Joining {
  who: "invited" | "approved" | "anyone";
  confirm: boolean; // a link is sent, to be opened first
  operators: OperatorsSee;
}

// What those who run the relay are shown of people's machines.
export interface OperatorsSee {
  machines: boolean; // their names, and which are online
  actions: boolean; // what's done on them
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

// What those who run the relay see, for whoever joins it or is adding a
// machine: what they're shown, and what they aren't.
export function operatorsSee({ machines, actions }: OperatorsSee, adding: boolean): { shown: string[]; rest: string } {
  const shown = [];
  if (!adding) shown.push("Your email address, and when and from where you sign in");
  if (machines) shown.push(adding ? "This machine's name, and when it's online" : "The names of your machines, and which are online");
  else if (!adding) shown.push("How many machines you have");
  if (actions) shown.push(`What's done on ${adding ? "it" : "your machines"}: who, when and from where`);
  const names = adding ? "this machine's name" : "your machines' names";
  const done = `what's done on ${adding ? "it" : "them"}`;
  const hidden = [...(machines ? [] : [names]), ...(actions ? [] : [done])].join(" or ");
  const courtesy = hidden === "" ? "" : `They aren't shown ${hidden}, but whoever has the server could find out. `;
  return { shown, rest: `${courtesy}Nobody there can see what's on your screens, in your files or what you type.` };
}
