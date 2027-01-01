// What a fleet can say of its machines' settings, as its page shows them. The
// machines have the last word on each (agent/linux/src/config.rs and
// agent/windows/service/config.cpp): one they don't know, or a value they
// don't take, changes nothing there. What's here is what there is to pick.
import { counted } from "./groups.js";
import { PROFILES, type Profile, type Said as Recommended, looser, ownOf, settingsOf } from "./recommended.js";
import { type Fleet, type Setting, type Settings, loosens, readSettings } from "./security/fleet.js";

export interface FleetSetting {
  key: string;
  label: string;
  hint?: string;
  // The values as in the list, each with its name, the one that lets people do
  // the most first.
  values: readonly (readonly [string, string])[];
  // The value that lets people do more than the others: machines take it only
  // if they were set up to.
  looser?: string;
  // Machines keep it once they've heard it, whatever the fleet says later:
  // only someone at each of them sets it back.
  forGood?: true;
}

const ON_OFF = [["true", "On"], ["false", "Off"]] as const;

export const FLEET_SETTINGS: readonly { name: string; settings: readonly FleetSetting[] }[] = [
  {
    name: "Terminal and scripts",
    settings: [
      { key: "shell.enabled", label: "Terminals", values: ON_OFF, looser: "true" },
      { key: "scripts.enabled", label: "Scripts", hint: "Where terminals are on", values: ON_OFF, looser: "true" },
      {
        key: "shell.system",
        label: "As System",
        hint: "Terminals and scripts with full control of the computer; root on Linux",
        values: ON_OFF,
        looser: "true",
      },
      {
        key: "shell.keep_minutes",
        label: "Left running",
        hint: "How long a terminal goes on without anyone",
        values: [["10080", "A week"], ["1440", "A day"], ["480", "8 hours"], ["60", "An hour"], ["0", "Not at all"]],
      },
    ],
  },
  {
    name: "Files",
    settings: [
      { key: "files.enabled", label: "Files", hint: "In and out of the drop folder", values: ON_OFF, looser: "true" },
      {
        key: "files.max_size",
        label: "The largest file",
        values: [
          ["68719476736", "64 GB"],
          ["10737418240", "10 GB"],
          ["1073741824", "1 GB"],
          ["104857600", "100 MB"],
        ],
      },
    ],
  },
  {
    name: "Screen",
    settings: [
      { key: "displays.shareable", label: "Displays", values: [["all", "All"], ["primary", "Only the primary one"]], looser: "all" },
      {
        key: "stream.quality",
        label: "Quality",
        hint: "Until a viewer picks another",
        values: [["auto", "Auto"], ["max", "Max"], ["high", "High"], ["balanced", "Balanced"], ["low", "Low"]],
      },
      { key: "audio.enabled", label: "Sound", hint: "On Windows", values: ON_OFF },
      {
        key: "clipboard.mode",
        label: "Clipboard",
        hint: "On Windows",
        values: [["sync", "Every copy is sent to viewers"], ["pull", "Paste in, and read when asked"], ["off", "Off"]],
      },
      { key: "clipboard.images", label: "Copied pictures", hint: "On Windows", values: ON_OFF },
    ],
  },
  {
    name: "Health",
    settings: [
      { key: "metrics.enabled", label: "Health", hint: "Numbers, history and alerts", values: ON_OFF },
      {
        key: "metrics.history_days",
        label: "History",
        values: [["90", "90 days"], ["30", "30 days"], ["7", "7 days"], ["1", "A day"]],
      },
    ],
  },
  {
    name: "Who decides",
    settings: [
      {
        key: "update.policy",
        label: "New versions of Hawk",
        hint: "On Windows",
        values: [["notify", "Someone installs them"], ["off", "None"]],
        forGood: true,
      },
      {
        key: "remote.loosen",
        label: "Letting people do more",
        hint: "Terminals, files, System and every display",
        values: [["wait", "By its fleet, after a wait"], ["machine", "Only at the machine"]],
        forGood: true,
      },
      {
        key: "remote.access",
        label: "New access counts",
        hint: "For people who are given something new, not when it's taken away",
        values: [["wait", "After a wait"], ["accept", "Once accepted at the machine"]],
        forGood: true,
      },
      {
        key: "remote.wait_hours",
        label: "The wait",
        hint: "Where something waits; those who could stop it are told at once",
        values: [["24", "A day"], ["72", "3 days"], ["168", "A week"]],
        forGood: true,
      },
    ],
  },
];

const ALL = FLEET_SETTINGS.flatMap(({ settings }) => settings);
const find = (key: string): FleetSetting | undefined => ALL.find((setting) => setting.key === key);

export const valueName = (key: string, value: string): string =>
  find(key)?.values.find(([one]) => one === value)?.[1] ?? value;

// Those it says that this page doesn't know; they stay as they are.
export const others = (settings: Settings): string[] => [...settings.keys()].filter((key) => find(key) === undefined);

// With a setting changed; null to say nothing of it.
export function withSetting(settings: Settings, key: string, value: string | null): Settings {
  const next = new Map(settings);
  if (value === null) next.delete(key);
  else next.set(key, { value, looser: find(key)?.looser === value });
  return next;
}

// What the fleets above say of it, the nearest first.
export function inherited(fleet: Fleet, id: string, key: string): { value: string; from: string } | null {
  for (const { inner } of fleet.upwards(id).slice(1)) {
    const setting = inner.settings.get(key);
    if (setting !== undefined) return { value: setting.value, from: inner.name };
  }
  return null;
}

// How many machines go by what this fleet says of it: not those in a fleet
// inside that says something itself.
export function reachedBy(fleet: Fleet, id: string, key: string): number {
  return [...fleet.machines.values()].filter((machine) => {
    for (const { id: at, inner } of fleet.upwards(machine.fleet)) {
      if (at === id) return true;
      if (inner.settings.has(key)) return false;
    }
    return false;
  }).length;
}

const words = (key: string, value: string): string => {
  const name = valueName(key, value);
  return `${find(key)?.label ?? key} ${name === "On" || name === "Off" ? name.toLowerCase() : `“${name}”`}`;
};

export interface Said {
  text: string;
  kind: "looser" | "for good" | "";
}

// Said before it's signed, a line for each change: "Terminals on, for 500
// machines."
export function saidOf(fleet: Fleet, id: string, before: Settings, after: Settings): Said[] {
  const keys = [...new Set([...ALL.map(({ key }) => key), ...before.keys(), ...after.keys()])];
  const same = (one?: Setting, other?: Setting): boolean => one?.value === other?.value && one?.looser === other?.looser;
  return keys.flatMap((key): Said[] => {
    const setting = after.get(key);
    if (same(setting, before.get(key))) return [];
    const count = counted(reachedBy(fleet, id, key), "machine");
    if (setting !== undefined) {
      const forGood = find(key)?.forGood === true;
      return [{ text: `${words(key, setting.value)}, for ${count}.`, kind: setting.looser ? "looser" : forGood ? "for good" : "" }];
    }
    const above = inherited(fleet, id, key);
    const then = above === null ? "each machine's own" : `what ${above.from} says (${valueName(key, above.value)})`;
    // It may have held them back.
    const kind = loosens(after, before) && before.get(key)?.looser !== true && find(key)?.looser !== undefined ? "looser" : "";
    return [{ text: `${find(key)?.label ?? key}: ${then}, for ${count}.`, kind }];
  });
}

// For the log: "Terminals on, Quality “Low”".
export function settingsText(text: string): string {
  const settings = readSettings(text);
  if (settings === null || settings.size === 0) return "nothing said any more";
  return [...settings].map(([key, { value }]) => words(key, value)).join(", ");
}

// What a fleet can say of a profile. Not what its machines would keep for
// good, unless being strict about that is what the profile is for.
function saidIn(profile: Profile, byRelay: Recommended): Map<string, string> {
  const own = ownOf(profile, byRelay);
  return new Map(
    Object.entries(settingsOf(profile, byRelay)).filter(([key, value]) => {
      const setting = find(key);
      if (setting?.values.some(([one]) => one === value) !== true) return false;
      return setting.forGood !== true || (key in own && !looser({ [key]: value }, {}).some((one) => one.key === key));
    }),
  );
}

// With all of it said, over what was.
export function withProfile(settings: Settings, profile: Profile, byRelay: Recommended): Settings {
  let next = settings;
  for (const [key, value] of saidIn(profile, byRelay)) next = withSetting(next, key, value);
  return next;
}

// The profile a fleet's settings are as, if they say all of it.
export const profileSaid = (settings: Settings, byRelay: Recommended): Profile | undefined =>
  // The one that says the most, where one says no more than another.
  PROFILES.map((profile) => ({ profile, said: saidIn(profile, byRelay) }))
    .filter(({ said }) => [...said].every(([key, value]) => settings.get(key)?.value === value))
    .sort((one, other) => other.said.size - one.said.size)[0]?.profile;
