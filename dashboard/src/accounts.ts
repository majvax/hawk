// As whom something is done on a machine: whoever is signed in there, one of
// its people's accounts by name, or the account with full control. As the
// machines have it (agent/linux/src/account.rs).

export type Account = "user" | "system" | `account:${string}`;

// One the machine offers. Without a name, nobody is signed in there.
export interface OfferedAccount {
  id: Account;
  name: string | null;
}

export const isAccount = (value: unknown): value is Account =>
  value === "user" || value === "system" || (typeof value === "string" && /^account:[^]/.test(value));

export const accountOf = (value: unknown): Account => (isAccount(value) ? value : "user");

export const named = (name: string): Account => `account:${name}`;

// Of one that's by name.
export const nameOf = (account: string): string | null =>
  account.startsWith("account:") ? account.slice("account:".length) : null;

export function parseOffered(value: unknown): OfferedAccount[] {
  if (!Array.isArray(value)) return [];
  return value.flatMap((one: unknown) => {
    if (typeof one !== "object" || one === null) return [];
    const { id, name } = one as Record<string, unknown>;
    // A kind this dashboard doesn't know is left out.
    return isAccount(id) ? [{ id, name: typeof name === "string" ? name : null }] : [];
  });
}

export function accountLabel(account: Account, offered: readonly OfferedAccount[]): string {
  const name = offered.find(({ id }) => id === account)?.name ?? null;
  if (account === "user") return name === null ? "Signed-in user" : `Signed-in user (${name})`;
  return name ?? nameOf(account) ?? "SYSTEM";
}

// The account with full control where such a script runs.
export const systemName = (language: string): string => (language === "shell" ? "root" : "SYSTEM");

// Goes after what's done: nothing for the signed-in user, which is the usual.
export function asWhom(account: Account, language: string): string {
  if (account === "user") return "";
  return ` as ${nameOf(account) ?? systemName(language)}`;
}
