// Finding machines among many: by words, and by the tags this account gave
// them. app/lib/machine_filter.dart does the same: change them together.
import type { Machine } from "./protocol.js";

export type Only = "attention" | "offline";

export interface MachineFilter {
  text: string;
  tags: readonly string[]; // it has all of these
  only: Only | null;
}

export const NO_FILTER: MachineFilter = { text: "", tags: [], only: null };

const same = (a: string, b: string): boolean => a.toLowerCase() === b.toLowerCase();

export const isFiltering = (filter: MachineFilter): boolean => filter.text.trim() !== "" || filter.tags.length > 0 || filter.only !== null;

// Something there waits for someone: `alerting` says whether an alert is on.
export const needsAttention = (machine: Machine, alerting: boolean): boolean =>
  alerting || machine.fleet === null || (machine.waiting ?? []).length > 0;

// Every word is somewhere in its names, its owner's address or its tags.
export function filterMachines(
  machines: Machine[],
  filter: MachineFilter,
  alerting: (id: string) => boolean = () => false,
): Machine[] {
  if (!isFiltering(filter)) return machines;
  const words = filter.text.toLowerCase().split(/\s+/).filter(Boolean);
  return machines.filter((machine) => {
    if (filter.only === "offline" && machine.online) return false;
    if (filter.only === "attention" && !needsAttention(machine, alerting(machine.id))) return false;
    const tags = machine.tags ?? [];
    if (!filter.tags.every((wanted) => tags.some((tag) => same(tag, wanted)))) return false;
    const said = [machine.name, machine.hostname, machine.ownerEmail, ...tags].join("\n").toLowerCase();
    return words.every((word) => said.includes(word));
  });
}

// Every tag in use and on how many machines, by name.
export function tagCounts(machines: readonly Machine[]): { tag: string; count: number }[] {
  const counts = new Map<string, { tag: string; count: number }>();
  for (const tag of machines.flatMap((machine) => machine.tags ?? [])) {
    const entry = counts.get(tag.toLowerCase());
    if (entry === undefined) counts.set(tag.toLowerCase(), { tag, count: 1 });
    else entry.count += 1;
  }
  return [...counts.values()].sort((a, b) => a.tag.localeCompare(b.tag));
}

// With a tag put on or taken off, whatever its case.
export function toggleTag(tags: readonly string[], tag: string): string[] {
  const without = tags.filter((other) => !same(other, tag));
  return without.length < tags.length ? without : [...tags, tag];
}
