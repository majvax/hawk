// What waits at a PC to be accepted (setup/src/waiting.rs), in the words the
// dashboard has for it: who's at the PC may never have seen one.

import { settingsText } from "../fleetSettings.js";
import { accountSections, accountsIn, levelOf, sectionsFor } from "../permissions.js";

export interface Waiting {
  number: number;
  by: string;
  people: Record<string, string>;
  settings: string;
  // Seconds until it counts; null if that's for someone here to accept.
  left: number | null;
}

export interface Told {
  text: string;
  // What that is, each thing by its name.
  detail: string | null;
}

export function told({ people, settings }: Pick<Waiting, "people" | "settings">): Told[] {
  const lines = Object.entries(people).map(([person, list]): Told => {
    const permissions = list.split(",");
    const level = levelOf(permissions);
    if (level === "Owner") return { text: `${person} owns the fleet, and may do everything`, detail: null };
    const fits = (): boolean => true;
    const names = [
      ...sectionsFor(fits).flatMap(({ ticks }) => ticks),
      ...accountSections(accountsIn(permissions), fits).flatMap(({ ticks }) => ticks),
    ].filter(({ id }) => permissions.includes(id)).map(({ label }) => label);
    return { text: `${person}: ${level}`, detail: [...new Set(names)].join(", ") || null };
  });
  return settings === "" ? lines : [...lines, { text: settingsText(settings), detail: null }];
}
