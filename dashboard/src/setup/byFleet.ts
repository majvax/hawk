// What the PC's fleets decide of its settings, which counts instead of what
// its own config says (setup/src/agent.rs).
import type { Said } from "../recommended.js";

export interface ByFleet {
  value: string;
  // The fleet's name.
  by: string;
  // It lets people do more, and only counts while this PC takes that from afar.
  looser: boolean;
}

// Those that count with these settings of the PC's own.
export const counting = (own: Said, all: Record<string, ByFleet>): Record<string, ByFleet> =>
  Object.fromEntries(Object.entries(all).filter(([, { looser }]) => !looser || own["remote.loosen"] !== "machine"));

// What the PC goes by.
export const withFleets = (own: Said, all: Record<string, ByFleet>): Said => ({
  ...own,
  ...Object.fromEntries(Object.entries(counting(own, all)).map(([key, { value }]) => [key, value])),
});

// What to save: terminals as System aren't shown without terminals, so they
// don't stay on unseen, to come back with those.
export const asShown = (own: Said, all: Record<string, ByFleet>): Said =>
  withFleets(own, all)["shell.enabled"] === "true" ? own : { ...own, "shell.system": "false" };
