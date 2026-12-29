// Scripts that run by themselves: how the machines tell of them, and how
// that's shown. The machines work out when each is due (agent/linux/src/schedule.rs
// and agent/windows/service/schedule.hpp), by their own clocks.
import { type Account, accountOf } from "../accounts.js";
import { type RunRecord, parseRun } from "./protocol.js";

// Those of the fields that `every` needs; the others don't matter.
export interface When {
  every: "hours" | "days" | "month";
  hours: number; // how many apart, counted from midnight
  days: number[]; // of the week, Monday being 1
  day: number; // of the month, or its last if it's shorter
  hour: number;
  minute: number;
}

export const HOURS_APART: readonly number[] = [1, 2, 3, 4, 6, 8, 12];
export const WEEK: readonly (readonly [number, string])[] = [
  [1, "Mon"],
  [2, "Tue"],
  [3, "Wed"],
  [4, "Thu"],
  [5, "Fri"],
  [6, "Sat"],
  [7, "Sun"],
];
export const EVERY_NIGHT: When = { every: "days", hours: 6, days: [1, 2, 3, 4, 5, 6, 7], day: 1, hour: 3, minute: 0 };

export interface Schedule {
  id: string;
  name: string;
  language: string;
  minutes: number;
  account: Account;
  when: When;
  catchUp: boolean; // one missed while the machine was off runs once it's back
  paused: boolean;
  next: number | null; // unix milliseconds
  latest: RunRecord | null;
}

// What one machine has of a schedule, or was asked to have.
export interface Planned {
  machineId: string;
  machine: string;
  schedule: Schedule | null; // null until it says
  busy: boolean;
  message: string | null; // why it didn't do what it was asked
}

export interface ScheduleGroup {
  id: string;
  schedule: Schedule;
  machines: Planned[];
}

// Short enough to have the turn's time after it, in the id of a run.
export const newScheduleId = (): string => crypto.randomUUID().replaceAll("-", "").slice(0, 20);

export function parseSchedule(raw: unknown): Schedule | null {
  if (typeof raw !== "object" || raw === null) return null;
  const { id, name, language, minutes, account, when, catch_up, paused, next, latest } = raw as Record<string, unknown>;
  const parsed = parseWhen(when);
  if (typeof id !== "string" || parsed === null) return null;
  return {
    id,
    name: typeof name === "string" ? name : "Script",
    language: typeof language === "string" ? language : "",
    minutes: typeof minutes === "number" ? minutes : 0,
    account: accountOf(account),
    when: parsed,
    catchUp: catch_up === true,
    paused: paused === true,
    next: typeof next === "number" ? next : null,
    latest: parseRun(latest),
  };
}

function parseWhen(raw: unknown): When | null {
  if (typeof raw !== "object" || raw === null) return null;
  const { every, hours, days, day, hour, minute } = raw as Record<string, unknown>;
  if (every !== "hours" && every !== "days" && every !== "month") return null;
  const number = (value: unknown, otherwise: number): number => (typeof value === "number" ? value : otherwise);
  return {
    every,
    hours: number(hours, 1),
    days: Array.isArray(days) ? days.filter((one) => typeof one === "number") : [],
    day: number(day, 1),
    hour: number(hour, 0),
    minute: number(minute, 0),
  };
}

const two = (value: number): string => String(value).padStart(2, "0");
export const timeOf = ({ hour, minute }: Pick<When, "hour" | "minute">): string => `${two(hour)}:${two(minute)}`;

export function describeWhen(when: When): string {
  const at = timeOf(when);
  if (when.every === "hours") {
    return when.hours === 1 ? `Every hour, at :${two(when.minute)}` : `Every ${when.hours} hours, from 00:${two(when.minute)}`;
  }
  if (when.every === "month") return `On day ${when.day} of the month${when.day > 28 ? ", or its last," : ""} at ${at}`;
  const days = WEEK.filter(([day]) => when.days.includes(day));
  const numbers = days.map(([day]) => day).join("");
  if (numbers === "1234567") return `Every day at ${at}`;
  if (numbers === "12345") return `Monday to Friday at ${at}`;
  return `${days.map(([, name]) => name).join(", ")} at ${at}`;
}

// Everything but when it's next and how it went: whether two machines have
// the same.
export const termsOf = ({ name, language, minutes, account, when, catchUp, paused }: Schedule): string =>
  JSON.stringify([name, language, minutes, account, describeWhen(when), catchUp, paused]);

// By schedule, the machines that have it together. `plans` has those sent from
// here, for one that no machine has said it has.
export function groupSchedules(
  planned: ReadonlyMap<string, readonly Planned[]>,
  plans: ReadonlyMap<string, Schedule>,
): ScheduleGroup[] {
  const groups: ScheduleGroup[] = [];
  for (const [id, machines] of planned) {
    const schedule = machines.find((one) => one.schedule !== null)?.schedule ?? plans.get(id);
    if (schedule !== undefined) groups.push({ id, schedule, machines: [...machines].sort((a, b) => a.machine.localeCompare(b.machine)) });
  }
  return groups.sort((a, b) => a.schedule.name.localeCompare(b.schedule.name) || a.id.localeCompare(b.id));
}
