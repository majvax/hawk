// What a machine lets this viewer open: which shells, as which account, and
// in 64 or 32 bits. The machine lists only what would work right now, and
// checks every request again. The last pick is kept in this browser, per
// machine.

import { type Account, type OfferedAccount, isAccount, nameOf, parseOffered } from "../accounts.js";

export interface ShellOption {
  id: string;
  name: string;
  accounts: Account[];
  bits: number[]; // empty: the machine's own command, whatever that is
}

// One of this account's shells that's still there: running, or ended with
// nobody watching.
export interface RunningShell {
  id: string;
  name: string;
  account: Account;
  bits: number | null;
  attached: boolean; // open in another tab or on another device
}

export interface ShellChoices {
  // Those this viewer may use, though a machine lists only so many.
  accounts: OfferedAccount[];
  shells: ShellOption[];
  running: RunningShell[];
  // How long a shell goes on without its viewer. 0: it ends with the view,
  // as on a machine too old to say.
  keepMinutes: number;
}

export interface ShellChoice {
  shell: string;
  account: Account;
  bits: number | null;
}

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

function parseRunning(value: unknown): RunningShell | null {
  if (typeof value !== "object" || value === null) return null;
  const { id, name, account, bits, attached } = value as Record<string, unknown>;
  if (typeof id !== "string" || typeof name !== "string" || !isAccount(account)) return null;
  return { id, name, account, bits: typeof bits === "number" ? bits : null, attached: attached === true };
}

// The machine's list, or null for anything that isn't one.
export function parseChoices(value: unknown): ShellChoices | null {
  if (typeof value !== "object" || value === null) return null;
  const { accounts, shells, running, keep_minutes: keep } = value as Record<string, unknown>;
  if (!Array.isArray(shells)) return null;
  return {
    accounts: parseOffered(accounts),
    shells: shells.map(parseOption).filter((option) => option !== null),
    running: Array.isArray(running) ? running.map(parseRunning).filter((shell) => shell !== null) : [],
    keepMinutes: typeof keep === "number" ? keep : 0,
  };
}

// The nearest thing to `wanted` the machine offers now; null when it offers
// nothing. SYSTEM only when it was asked for, or is all there is. Those
// who may use any account (`any`) can name one that isn't in the list: the
// machine says if there's none.
export function settleChoice(wanted: ShellChoice | null, choices: ShellChoices, any = false): ShellChoice | null {
  const option = choices.shells.find(({ id }) => id === wanted?.shell) ?? choices.shells[0];
  if (option === undefined) return null;
  const account =
    wanted !== null && (option.accounts.includes(wanted.account) || (any && nameOf(wanted.account) !== null))
      ? wanted.account
      : (option.accounts.find((one) => one === "user") ?? option.accounts.find((one) => one !== "system") ?? "system");
  const bits = option.bits.find((bit) => bit === wanted?.bits) ?? option.bits[0] ?? null;
  return { shell: option.id, account, bits };
}

// Accounts this shell can't be opened as, but another one can: SYSTEM never
// gets the machine's default. Each with the first that has it.
export function withAnotherShell(shell: string, choices: ShellChoices): { account: Account; shell: ShellOption }[] {
  const here = choices.shells.find(({ id }) => id === shell)?.accounts ?? [];
  return choices.accounts.flatMap(({ id }) => {
    const other = here.includes(id) ? undefined : choices.shells.find(({ accounts }) => accounts.includes(id));
    return other === undefined ? [] : [{ account: id, shell: other }];
  });
}

// What the terminal opens by itself: the last pick, the signed-in user or the
// only account there is, but never SYSTEM, which takes a click. Null when
// that leaves nothing.
export function automaticChoice(wanted: ShellChoice | null, choices: ShellChoices, any = false): ShellChoice | null {
  const last = wanted?.account === "system" ? null : wanted;
  const people = choices.accounts.filter(({ id }) => id !== "system" && choices.shells.some(({ accounts }) => accounts.includes(id)));
  const settled = settleChoice(last ?? (wanted === null ? null : { ...wanted, account: "user" }), choices, any);
  if (settled === null || settled.account === "system") return null;
  const sure = settled.account === "user" || settled.account === last?.account || people.length === 1;
  return sure ? settled : null;
}

// "Command Prompt (32-bit)"; the usual 64 goes without saying.
export function choiceName(choice: ShellChoice, choices: ShellChoices): string {
  return shellName(choices.shells.find(({ id }) => id === choice.shell)?.name ?? "Shell", choice.bits);
}

export function shellName(name: string, bits: number | null): string {
  return bits === 32 ? `${name} (32-bit)` : name;
}

// "8 hours", "90 minutes".
export function describeMinutes(minutes: number): string {
  const [count, unit] = minutes % 60 === 0 ? [minutes / 60, "hour"] : [minutes, "minute"];
  return `${count} ${unit}${count === 1 ? "" : "s"}`;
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
