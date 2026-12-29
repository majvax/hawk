// What machines say doesn't count yet: changes to their fleet that let people
// do more there, which they wait with or have someone there accept
// (agent/linux/src/access.rs).
import { settingsText } from "./fleetSettings.js";
import type { Machine, WaitingChange } from "./protocol.js";

// A change, and the machines that wait with it.
export interface Waits {
  change: WaitingChange;
  machines: Machine[];
}

// Each change once, the newest first: a group can let someone in on hundreds
// of machines. All of one top fleet, whose changes are numbered.
export function waitsOn(machines: readonly Machine[]): Waits[] {
  const all = new Map<number, Waits>();
  for (const machine of machines) {
    for (const change of machine.waiting ?? []) {
      const known = all.get(change.number);
      if (known === undefined) all.set(change.number, { change, machines: [machine] });
      else {
        known.machines.push(machine);
        // Until the last of them has it.
        if (known.change.until !== null && (change.until === null || change.until > known.change.until)) known.change = change;
      }
    }
  }
  return [...all.values()].sort((a, b) => b.change.number - a.change.number);
}

// "ana@example.com may do more", "Terminals on".
export function waitsText({ people, settings }: WaitingChange): string {
  const [first, ...others] = people;
  const parts = first === undefined ? [] : [others.length === 0 ? `${first} may do more` : `${first} and ${others.length} ${others.length === 1 ? "other" : "others"} may do more`];
  if (settings !== "") parts.push(settingsText(settings));
  return parts.join("; ");
}
