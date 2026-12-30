// Changes that wait for a second person, in words: whoever agrees to one signs
// what is said here. The rules are in security/fleet.ts.
import { saidOf } from "./fleetSettings.js";
import { comingTo, counted, coversText, listed, machinesOf, said } from "./groups.js";
import { type Fleet, type Offer, type Place, type Proposal, Permissions, type SecondPerson, readSettings } from "./security/fleet.js";

type Name = (machine: string) => string;

export interface Told {
  text: string;
  // For how long someone is let in, if that's what it does.
  limits: { from: number | null; until: number | null; once: boolean } | null;
}

export function proposalText(fleet: Fleet, { kind, fields }: Pick<Proposal, "kind" | "fields">, name: Name): Told {
  const get = (field: string): string => fields.get(field) ?? "";
  const list = (field: string): string[] => (get(field) === "" ? [] : get(field).split(","));
  const time = (field: string): number | null => (get(field) === "-" ? null : Number(get(field)));
  const given = new Permissions(new Set(list("permissions")));
  const limits = { from: time("from"), until: time("until"), once: get("once") === "1" };
  const only = (text: string): Told => ({ text, limits: null });
  switch (kind) {
    case "settings": {
      const inner = fleet.fleets.get(get("id"));
      const lines = saidOf(fleet, get("id"), inner?.settings ?? new Map(), readSettings(get("settings")) ?? new Map());
      return only(`${inner?.name}: ${lines.map(({ text }) => text).join(" ")}`);
    }
    case "move-machine":
      return only(`Move ${name(get("id"))} to ${fleet.fleets.get(get("into"))?.name}, whose settings let people do more.`);
    case "own": {
      const place = get("place") as Place;
      const after = fleet.withOwn(place, get("on") === "0" ? null : new Set(list("kept")));
      const into = comingTo(fleet, place).filter(
        ({ id, group: { covers } }) => after.reaches(id, covers, place) && !fleet.reaches(id, covers, place),
      );
      const id = place.slice(place.indexOf(":") + 1);
      const where = place.startsWith("machine:") ? name(id) : fleet.fleets.get(id)?.name;
      return only(`Let ${listed(into.map(({ group }) => group.name ?? "")) || "groups from above"} reach ${where}, which has only permissions of its own.`);
    }
    case "group": {
      const covers = new Set(list("covers") as Place[]);
      const who = counted(fleet.groups.get(get("id"))?.people.size ?? 0, "person", "people");
      const where = coversText(fleet, covers, name);
      return only(`Change the group “${get("name")}”, for ${where}. ${said(who, given, machinesOf(fleet, get("id"), covers).length)}`);
    }
    case "put": {
      const group = fleet.groups.get(get("group"));
      if (group === undefined) return only("Put someone in a group that's gone.");
      const lets = said(get("address"), group.permissions, machinesOf(fleet, get("group"), group.covers).length);
      return { text: `Put ${get("address")} in “${group.name}”. ${lets}`, limits };
    }
    case "offer": {
      const machines = counted(fleet.machines.size, "machine");
      const then = keepsText(fleet.ownerAddress, get("stays") !== "");
      return only(`Hand ${fleet.fleets.get(fleet.id)?.name} over to ${get("address")}, with ${machines}. Once they take it, ${then}.`);
    }
    case "share":
      return { text: `Share ${name(get("machine"))} with ${get("address")}. ${said(get("address"), given, 1)}`, limits };
    case "second-person": {
      const second = get("machines") === "-" ? null : { machines: Number(get("machines")), hours: Number(get("hours")) };
      return only(`Change the rule for large changes. ${ruleText(second)}`);
    }
    default:
      return only(kind);
  }
}

// What whoever had a fleet has left once it's taken over.
export const keepsText = (who: string, stays: boolean, until = "the new owner says"): string =>
  stays
    ? `${who} ${who === "you" ? "stay" : "stays"} as an administrator, until ${until} otherwise`
    : `${who} can't reach it any more`;

// Null once it's over.
export const offerOf = (fleet: Fleet, now: number): Offer | null =>
  fleet.offer !== null && now < fleet.ends(fleet.offer) ? fleet.offer : null;

export const hoursText = (hours: number): string => (hours % 24 === 0 ? counted(hours / 24, "day") : counted(hours, "hour"));

export const ruleText = (second: SecondPerson | null): string =>
  second === null
    ? "One person is enough for anything they may do."
    : "A second person has to agree when a setting lets people do more, when somebody gets access to " +
      `${second.machines === 1 ? "any machine" : `${second.machines} machines or more`}, and when they get a say in who has it. ` +
      `The owner can go ahead alone after ${hoursText(second.hours)}.`;

// Those to show someone: their own, those they've a say in, and all of them to
// who may see who has access.
export function proposalsFor(fleet: Fleet, me: string, now: number): [number, Proposal][] {
  const sees = fleet.permissions(me, `fleet:${fleet.id}`, now).has("access.see");
  return [...fleet.proposals].filter(([number, proposal]) => now < fleet.ends(proposal) && (sees || fleet.mayDrop(number, me, now)));
}

export const addressOf = (fleet: Fleet, person: string): string =>
  person === fleet.owner
    ? fleet.ownerAddress
    : ([...fleet.groups.values()].map(({ people }) => people.get(person)?.address).find((one) => one !== undefined) ??
      "someone who isn't in it any more");
