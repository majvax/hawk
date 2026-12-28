import type { MachineInfo } from "./metrics.js";

// What a machine is made of and what's installed on it, as it tells when asked
// (agent/linux/src/metrics/inventory.rs, agent/windows/service/inventory.cpp). The app's
// lib/inventory.dart does the same with it: change them together.

export interface Program {
  name: string;
  version: string;
  about?: string; // what it is, or who made it
  from: string; // "windows", "pacman", "apt", "rpm" or "flatpak"
  size?: number; // bytes on disk
  installed?: number; // unix seconds
  needed?: boolean; // nobody asked for it: another one needs it
}

export interface Inventory {
  t: number; // unix milliseconds
  hostname: string;
  os: string;
  arch: string;
  maker: string;
  model: string;
  board: string;
  firmware: string;
  cpu: MachineInfo["cpu"];
  memory: number;
  graphics: string[];
  disks: { model: string; size: number; kind: "nvme" | "ssd" | "hdd" }[];
  programs: Program[];
  more: number; // programs that didn't fit in the answer
}

export type ProgramKey = "name" | "version" | "size" | "installed";

// Those that match, by name or what they're about, in order. One whose size or
// day isn't known comes last either way.
export function sortPrograms(
  all: Program[],
  { filter = "", key = "name", descending = false, needed = true }: { filter?: string; key?: ProgramKey; descending?: boolean; needed?: boolean },
): Program[] {
  const wanted = filter.trim().toLowerCase();
  const byName = (a: Program, b: Program): number => a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
  return all
    .filter(
      (program) =>
        (needed || program.needed !== true) &&
        (program.name.toLowerCase().includes(wanted) || (program.about ?? "").toLowerCase().includes(wanted)),
    )
    .sort((a, b) => {
      const turn = descending ? -1 : 1;
      if (key === "name") return turn * byName(a, b);
      if (key === "version") return turn * a.version.localeCompare(b.version, undefined, { numeric: true }) || byName(a, b);
      const [left, right] = [a[key], b[key]];
      if (left === undefined || right === undefined) return Number(left === undefined) - Number(right === undefined) || byName(a, b);
      return turn * (left - right) || byName(a, b);
    });
}

const day = (seconds: number | undefined): string =>
  seconds === undefined ? "" : new Date(seconds * 1000).toISOString().slice(0, 10);

// For a spreadsheet, which would take a cell that starts like a formula for one.
export function programsCsv(programs: Program[]): string {
  const cell = (value: string | number | undefined): string => {
    const text = String(value ?? "");
    const safe = typeof value === "string" && /^[=+\-@\t\r]/.test(text) ? `'${text}` : text;
    return /[",\r\n]/.test(safe) ? `"${safe.replaceAll('"', '""')}"` : safe;
  };
  const rows = programs.map((one) =>
    [one.name, one.version, one.about, one.from, one.size, day(one.installed), one.needed === true ? "yes" : "no"].map(cell),
  );
  const head = ["Name", "Version", "About", "From", "Bytes", "Installed", "Needed by another"];
  return [head, ...rows].map((row) => `${row.join(",")}\r\n`).join("");
}

export const csvName = (machine: string): string => `${machine.replace(/[^A-Za-z0-9.-]+/g, "-")}-programs.csv`;
