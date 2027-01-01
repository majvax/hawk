// What a machine should allow until whoever has it wants more: Hawk's own
// recommendation, with what the relay recommends on top. Only what's stricter
// than Hawk's counts of that. The table is client/src/recommended.rs's: change
// them together, client/tests/recommended.json holds them to it.

export interface Choice {
  // As in the machine's config: the table, a dot, the key.
  key: string;
  label: string;
  // The loosest first: as in the config, by name, and what it lets someone do
  // that the next one doesn't.
  values: readonly (readonly [value: string, name: string, opens: string])[];
  hawk: string;
}

// Values by their keys.
export type Said = Readonly<Record<string, string>>;

export const CHOICES: readonly Choice[] = [
  {
    key: "shell.enabled",
    label: "Terminals and scripts",
    values: [
      ["true", "On", "Anyone who gets into your Hawk account can run programs here."],
      ["false", "Off", ""],
    ],
    hawk: "false",
  },
  {
    key: "shell.system",
    label: "Terminals as System",
    values: [
      ["true", "On", "Anyone who gets into your Hawk account can take over this whole computer, every account on it included."],
      ["false", "Off", ""],
    ],
    hawk: "false",
  },
  {
    key: "files.enabled",
    label: "Files",
    values: [
      ["true", "On", "Anyone who gets into your Hawk account can put files on this computer, and take those in its Hawk folder."],
      ["false", "Off", ""],
    ],
    hawk: "false",
  },
  {
    key: "displays.shareable",
    label: "Screens",
    values: [
      ["all", "All of them", "Whoever watches can see every screen, not only the main one."],
      ["primary", "Only the main one", ""],
    ],
    hawk: "all",
  },
  {
    key: "clipboard.mode",
    label: "Clipboard",
    values: [
      ["sync", "Every copy is sent", "Whoever is connected gets everything you copy here, passwords too."],
      ["pull", "Read when asked", "Whoever is connected can read what you last copied here."],
      ["off", "Off", ""],
    ],
    hawk: "pull",
  },
  {
    key: "update.policy",
    label: "New versions of Hawk",
    values: [
      ["auto", "By themselves", "New versions install without asking you. Only those signed by Hawk do."],
      ["notify", "When you say so", ""],
    ],
    hawk: "notify",
  },
  {
    key: "remote.loosen",
    label: "Turning these on from afar",
    values: [
      ["auto", "At once", "Anyone who gets into your Hawk account can turn on terminals, files and the rest, with nobody at this computer."],
      ["wait", "After a wait", "This computer's fleet can turn on terminals, files and the rest a day later, with nobody at this computer."],
      ["machine", "Never", ""],
    ],
    hawk: "machine",
  },
  {
    key: "remote.access",
    label: "New access counts",
    values: [
      ["auto", "At once", "Someone who is given access here has it before anyone can stop it."],
      ["wait", "After a wait", "Someone who is given access here has it a day later, unless it's stopped."],
      ["accept", "Once accepted", ""],
    ],
    hawk: "auto",
  },
];

export interface Looser {
  key: string;
  label: string;
  name: string;
  opens: string;
  // The value that is recommended.
  recommended: string;
  // By the relay, and not by Hawk.
  byRelay: boolean;
}

const place = (choice: Choice, value: string | undefined): number => choice.values.findIndex(([one]) => one === value);
const at = (choice: Choice, relay: Said): number => Math.max(place(choice, choice.hawk), place(choice, relay[choice.key]));

// Every setting as it's recommended.
export const recommended = (relay: Said): Record<string, string> =>
  Object.fromEntries(CHOICES.map((choice) => [choice.key, choice.values[at(choice, relay)]![0]]));

// Of what a relay recommends, what counts.
export const stricter = (relay: Said): Record<string, string> =>
  Object.fromEntries(
    CHOICES.filter((choice) => at(choice, relay) > place(choice, choice.hawk)).map(({ key }) => [key, recommended(relay)[key]!]),
  );

// Where `now` lets people do more. What it leaves out doesn't.
export function looser(now: Said, relay: Said): Looser[] {
  return CHOICES.flatMap((choice) => {
    const { key, label, values, hawk } = choice;
    if (key === "shell.system" && now["shell.enabled"] !== "true") return [];
    const [is, should] = [place(choice, now[key]), at(choice, relay)];
    if (is < 0 || is >= should) return [];
    const [, name, opens] = values[is]!;
    return [{ key, label, name, opens, recommended: values[should]![0], byRelay: should > place(choice, hawk) }];
  });
}

// "Off": what a value is called.
export const nameOf = (key: string, value: string): string =>
  CHOICES.find((choice) => choice.key === key)?.values.find(([one]) => one === value)?.[1] ?? value;

// What a machine is for: it fills its settings in, and is nothing more. The
// machine only ever knows of the settings.
export interface Profile {
  // For a command line.
  name: string;
  label: string;
  about: string;
  // Where it's otherwise than Hawk recommends.
  values: Said;
}

export const PROFILES: readonly Profile[] = [
  {
    name: "recommended",
    label: "Recommended",
    about: "Its screen, mouse and keyboard, and little else.",
    values: {},
  },
  {
    name: "personal",
    label: "Personal",
    about: "Your own computer: its terminals and files too.",
    values: { "shell.enabled": "true", "files.enabled": "true" },
  },
  {
    name: "server",
    label: "Server",
    about: "One with nobody at it: terminals as System and files too, and its fleet can turn on more, a day later.",
    values: { "shell.enabled": "true", "shell.system": "true", "files.enabled": "true", "remote.loosen": "wait" },
  },
  {
    name: "family",
    label: "Family PC",
    about: "Someone else's, that you help with: as recommended, but it updates by itself, and people you share it with wait a day.",
    values: { "update.policy": "auto", "remote.access": "wait" },
  },
];

export const profileNamed = (name: string): Profile | undefined => PROFILES.find((one) => one.name === name);

// What it says itself. Where that's stricter than Hawk, a relay may be stricter
// still.
export const ownOf = (profile: Profile, relay: Said): Record<string, string> =>
  Object.fromEntries(
    CHOICES.flatMap((choice) => {
      const says = place(choice, profile.values[choice.key]);
      if (says < 0) return [];
      const is = says > place(choice, choice.hawk) ? Math.max(says, at(choice, relay)) : says;
      return [[choice.key, choice.values[is]![0]]];
    }),
  );

// Every setting: the rest is as recommended.
export const settingsOf = (profile: Profile, relay: Said): Record<string, string> => ({
  ...recommended(relay),
  ...ownOf(profile, relay),
});

// The one these are as, of those there are; none if they're somebody's own.
export function profileOf(now: Said, relay: Said): Profile | undefined {
  const counts = CHOICES.filter(
    ({ key }) => now[key] !== undefined && (key !== "shell.system" || now["shell.enabled"] === "true"),
  );
  return PROFILES.find((profile) => {
    const wanted = settingsOf(profile, relay);
    return counts.length > 0 && counts.every(({ key }) => now[key] === wanted[key]);
  });
}
