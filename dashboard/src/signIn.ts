// Signing in to one of a machine's accounts with its password: for those who may
// use any that they know the password of (`terminal.open@password`, and the same
// for files and scripts). The machine checks it, and it counts for this
// connection to it: what's asked for as that account is then theirs to ask. The
// machine doesn't keep it, and neither does this page. The messages are
// agent/linux/src/sign_in.rs's.

import { type Account, accountOf } from "./accounts.js";

export const SIGN_IN = 64;
export const SIGNED_IN = 65;

export type SignIn = (account: Account, password: string) => Promise<Account>;

// What a SIGNED_IN says: the account, by the name to ask for it with, or
// what's wrong.
export function parseSignedIn(raw: unknown): { id: string; account: Account; problem: string | null } | null {
  if (typeof raw !== "object" || raw === null) return null;
  const { id, account, problem } = raw as Record<string, unknown>;
  if (typeof id !== "string") return null;
  return { id, account: accountOf(account), problem: typeof problem === "string" ? problem : null };
}

// What a machine says is wrong, as a sentence.
export const sentence = (problem: string): string => `${problem.charAt(0).toUpperCase()}${problem.slice(1)}.`;

// Those that wait for an answer on one channel.
export class SignIns {
  private readonly waiting = new Map<string, { resolve: (account: Account) => void; reject: (error: Error) => void }>();

  constructor(private readonly send: (op: number, header: object, data: Uint8Array) => boolean) {}

  // Gives back the account to ask for from then on.
  readonly ask: SignIn = (account, password) =>
    new Promise((resolve, reject) => {
      const id = crypto.randomUUID();
      this.waiting.set(id, { resolve, reject });
      if (!this.send(SIGN_IN, { id, account }, new TextEncoder().encode(password))) {
        this.waiting.delete(id);
        reject(new Error("the machine isn't connected"));
      }
    });

  handle(rawHeader: unknown): void {
    const answer = parseSignedIn(rawHeader);
    const asked = answer === null ? undefined : this.waiting.get(answer.id);
    if (answer === null || asked === undefined) return;
    this.waiting.delete(answer.id);
    if (answer.problem === null) asked.resolve(answer.account);
    else asked.reject(new Error(answer.problem));
  }

  // The view dropped, and what the machine took with it.
  drop(): void {
    for (const { reject } of this.waiting.values()) reject(new Error("the connection to the machine dropped"));
    this.waiting.clear();
  }
}
