// Scripts, the dashboard's side of agent/linux/src/scripts.rs (which has the table
// of messages) and agent/windows/service/scripts.hpp: change them together. They
// go over the shell channel, sealed like the rest of it.

export const SCRIPT_OP = {
  run: 32,
  part: 33,
  watch: 34,
  ack: 35,
  stop: 36,
  runs: 37,
  schedule: 38,
  schedules: 39,
  unschedule: 40,
  pause: 41,
  script: 42,
  state: 48,
  output: 49,
  listed: 50,
  error: 51,
  scheduled: 52,
  text: 53,
} as const;

export const MAX_SCRIPT_BYTES = 64 * 1024;
export const PART_BYTES = 16 * 1024;

// The kinds a machine can say it runs, in the order they're offered.
export const LANGUAGES: readonly { id: string; label: string; hint: string }[] = [
  { id: "shell", label: "Shell", hint: "For Linux. Runs in bash, or in what the first line names: #!/usr/bin/env python3" },
  { id: "powershell", label: "PowerShell", hint: "For Windows, in the PowerShell it comes with" },
  { id: "pwsh", label: "PowerShell 7", hint: "For Windows PCs that have it installed" },
  { id: "cmd", label: "Command Prompt", hint: "For Windows, as a batch file" },
];

// The account with full control where such a script runs.
export const systemName = (language: string): string => (language === "shell" ? "root" : "SYSTEM");

export const languageLabel = (id: string): string => LANGUAGES.find((language) => language.id === id)?.label ?? id;

export type RunState = "waiting" | "running" | "done" | "timed_out" | "stopped" | "failed" | "interrupted";

const STATES: readonly string[] = ["waiting", "running", "done", "timed_out", "stopped", "failed", "interrupted"];

export interface RunRecord {
  id: string;
  name: string;
  language: string;
  minutes: number;
  system: boolean;
  state: RunState;
  code: number | null;
  message: string | null;
  sent: number; // unix milliseconds
  started: number | null;
  ended: number | null;
  length: number; // bytes printed, of which the last are kept
  from: number; // where what's kept starts
  mine: boolean; // sent by this account
  schedule: string | null; // whose turn it was, if nobody sent it just then
}

export const isOver = (state: RunState): boolean => state !== "waiting" && state !== "running";

export function parseRun(raw: unknown): RunRecord | null {
  if (typeof raw !== "object" || raw === null) return null;
  const run = raw as Record<string, unknown>;
  const number = (value: unknown): number | null => (typeof value === "number" && Number.isFinite(value) ? value : null);
  const text = (value: unknown): string | null => (typeof value === "string" ? value : null);
  const [id, state] = [text(run.id), text(run.state)];
  if (id === null || state === null || !STATES.includes(state)) return null;
  return {
    id,
    name: text(run.name) ?? "Script",
    language: text(run.language) ?? "",
    minutes: number(run.minutes) ?? 0,
    system: run.account === "system",
    state: state as RunState,
    code: number(run.code),
    message: text(run.message),
    sent: number(run.sent) ?? 0,
    started: number(run.started),
    ended: number(run.ended),
    length: number(run.length) ?? 0,
    from: number(run.from) ?? 0,
    mine: run.mine !== false,
    schedule: text(run.schedule),
  };
}
