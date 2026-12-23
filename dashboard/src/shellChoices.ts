// What a machine lets this viewer open: which shells, as which account, and
// in 64 or 32 bits. The machine lists only what would work right now, and
// checks every request again. The last pick is kept in this browser, per
// machine.

export type ShellAccount = "user" | "system";

export interface ShellOption {
  id: string;
  name: string;
  accounts: ShellAccount[];
  bits: number[]; // empty: the machine's own command, whatever that is
}

export interface ShellChoices {
  user: string | null; // who is signed in on the machine
  shells: ShellOption[];
}

export interface ShellChoice {
  shell: string;
  account: ShellAccount;
  bits: number | null;
}

const isAccount = (value: unknown): value is ShellAccount => value === "user" || value === "system";

function parseOption(value: unknown): ShellOption | null {
  if (typeof value !== "object" || value === null) return null;
  const { id, name, accounts, bits } = value as Record<string, unknown>;
  if (typeof id !== "string" || typeof name !== "string" || !Array.isArray(accounts) || !Array.isArray(bits)) return null;
  const known = accounts.filter(isAccount);
  // An account this dashboard doesn't know is left out, and so is a shell
  // that has no other.
  if (known.length === 0 || !bits.every((bit) => typeof bit === "number")) return null;
  return { id, name, accounts: known, bits: bits as number[] };
}

// The machine's list, or null for anything that isn't one.
export function parseChoices(value: unknown): ShellChoices | null {
  if (typeof value !== "object" || value === null) return null;
  const { user, shells } = value as Record<string, unknown>;
  if (!Array.isArray(shells)) return null;
  return {
    user: typeof user === "string" ? user : null,
    shells: shells.map(parseOption).filter((option) => option !== null),
  };
}

// The nearest thing to `wanted` the machine offers now; null when it offers
// nothing. SYSTEM only when it was asked for, or is all there is.
export function settleChoice(wanted: ShellChoice | null, choices: ShellChoices): ShellChoice | null {
  const option = choices.shells.find(({ id }) => id === wanted?.shell) ?? choices.shells[0];
  if (option === undefined) return null;
  const account =
    wanted !== null && option.accounts.includes(wanted.account)
      ? wanted.account
      : option.accounts.includes("user")
        ? "user"
        : "system";
  const bits = option.bits.find((bit) => bit === wanted?.bits) ?? option.bits[0] ?? null;
  return { shell: option.id, account, bits };
}

// What the terminal opens by itself: the last pick, but never SYSTEM, which
// takes a click. Null when that leaves nothing.
export function automaticChoice(wanted: ShellChoice | null, choices: ShellChoices): ShellChoice | null {
  const shells = choices.shells.filter(({ accounts }) => accounts.includes("user"));
  return settleChoice(wanted === null ? null : { ...wanted, account: "user" }, { ...choices, shells });
}

// "Command Prompt (32-bit)"; the usual 64 goes without saying.
export function choiceName(choice: ShellChoice, choices: ShellChoices): string {
  const name = choices.shells.find(({ id }) => id === choice.shell)?.name ?? choice.shell;
  return choice.bits === 32 ? `${name} (32-bit)` : name;
}

const STORAGE_PREFIX = "hawk.shell.";

export function loadChoice(machineId: string): ShellChoice | null {
  try {
    const stored: unknown = JSON.parse(window.localStorage.getItem(STORAGE_PREFIX + machineId) ?? "null");
    if (typeof stored !== "object" || stored === null) return null;
    const { shell, account, bits } = stored as Record<string, unknown>;
    if (typeof shell !== "string" || !isAccount(account)) return null;
    return { shell, account, bits: typeof bits === "number" ? bits : null };
  } catch {
    return null; // storage blocked, or not ours
  }
}

export function saveChoice(machineId: string, choice: ShellChoice): void {
  try {
    window.localStorage.setItem(STORAGE_PREFIX + machineId, JSON.stringify(choice));
  } catch {
    // Not remembered, then.
  }
}
