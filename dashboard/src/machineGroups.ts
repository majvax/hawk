// The list of machines in parts: by the fleet each is in, or by tag.
// app/lib/machine_groups.dart does the same: change them together.
import { above } from "./groups.js";
import type { Machine } from "./protocol.js";
import type { Fleet } from "./security/fleet.js";

export type GroupBy = "fleet" | "tag" | "none";

export interface MachineGroup {
  name: string;
  machines: Machine[];
}

// Each one's, by its id.
export type FleetNames = ReadonlyMap<string, string>;

// What the fleets in a list are called for whoever has the key `me`. The top
// one of a person has only their address for a name.
export function fleetNames(fleet: Fleet, me: string): Map<string, string> {
  const top = fleet.fleets.get(fleet.id)?.name ?? "";
  const theirs = fleet.owner === me ? "Your machines" : `Shared by ${fleet.ownerAddress}`;
  return new Map(
    [...fleet.machines].map(([id, machine]) => {
      const path = above(fleet, machine.fleet).map((inner) => fleet.fleets.get(inner)?.name ?? "");
      if (top === fleet.ownerAddress) path.shift();
      return [id, path.length === 0 ? theirs : path.join(" / ")];
    }),
  );
}

const byName = (a: MachineGroup, b: MachineGroup): number => a.name.localeCompare(b.name);

// By tag, a machine with several is in each.
export function groupMachines(machines: Machine[], by: GroupBy, names: FleetNames): MachineGroup[] {
  if (by === "none") return machines.length === 0 ? [] : [{ name: "", machines }];
  const groups = new Map<string, MachineGroup>();
  const rest: Machine[] = [];
  const put = (name: string, machine: Machine): void => {
    const group = groups.get(name.toLowerCase()) ?? { name, machines: [] };
    group.machines.push(machine);
    groups.set(name.toLowerCase(), group);
  };
  for (const machine of machines) {
    const tags = machine.tags ?? [];
    if (by === "fleet" ? machine.fleet === null : tags.length === 0) rest.push(machine);
    // Until its list is read, whose it is says enough.
    else if (by === "fleet") put(names.get(machine.id) ?? (machine.owner ? "Your machines" : `Shared by ${machine.ownerEmail}`), machine);
    else for (const tag of tags) put(tag, machine);
  }
  const last = { name: by === "fleet" ? "Not added yet" : "Without a tag", machines: rest };
  return [...[...groups.values()].sort(byName), ...(rest.length > 0 ? [last] : [])];
}
