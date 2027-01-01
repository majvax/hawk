// The few settings of a machine that its page puts first, in the words setup
// asks with (recommended.ts), and what's to say of each. The others show as
// the machine describes them, under Advanced. app/lib/plain_settings.dart is
// the same: change them together.
import { type ConfigSetting, type SettingValue, byFleet, checkValue, isFixed, isOneWay } from "./machineConfig.js";
import { CHOICES, type Profile, type Said, looser, nameOf, profileOf, settingsOf } from "./recommended.js";

export interface PlainSetting {
  key: string;
  label: string;
  hint: string;
  // As in the config, each with its name.
  values: readonly (readonly [value: string, name: string])[];
}

const asked = (key: string, hint: string, ...more: (readonly [string, string])[]): PlainSetting => {
  const { label, values } = CHOICES.find((choice) => choice.key === key)!;
  return { key, label, hint, values: [...values.map(([value, name]) => [value, name] as const), ...more] };
};

// What it lets people do, whatever their access says.
export const ALLOWS: readonly PlainSetting[] = [
  asked("shell.enabled", "As whoever is signed in there"),
  asked("shell.system", "With full control of the computer: SYSTEM on Windows, root on Linux"),
  asked("files.enabled", "In and out of its Hawk folder"),
  asked("displays.shareable", "Those that viewers can see"),
  asked("clipboard.mode", "What's copied there"),
  {
    key: "audio.enabled",
    label: "Sound",
    hint: "What it plays, sent with the picture",
    values: [["true", "On"], ["false", "Off"]],
  },
];

// Who decides, and when it counts.
export const DECIDES: readonly PlainSetting[] = [
  asked("remote.loosen", "What lets people do more, once it's off"),
  asked("remote.access", "For someone who is given access, or more of it"),
];

export const UPDATES: readonly PlainSetting[] = [
  asked("update.policy", "Only those signed by Hawk install", ["off", "Never"]),
];

const PLAIN = [...ALLOWS, ...DECIDES, ...UPDATES];

export type Draft = Readonly<Record<string, SettingValue>>;

export const valueIn = (draft: Draft, setting: ConfigSetting): SettingValue => draft[setting.key] ?? setting.value;

// Those of `plain` this machine has. As System says nothing where there are no
// terminals.
export function shownOf(
  plain: readonly PlainSetting[],
  settings: readonly ConfigSetting[],
  draft: Draft,
): [PlainSetting, ConfigSetting][] {
  const shell = settings.find(({ key }) => key === "shell.enabled");
  const terminals = shell !== undefined && valueIn(draft, shell) === true;
  return plain.flatMap((one): [PlainSetting, ConfigSetting][] => {
    const setting = settings.find(({ key }) => key === one.key);
    return setting === undefined || (one.key === "shell.system" && !terminals) ? [] : [[one, setting]];
  });
}

export const advancedOf = (settings: readonly ConfigSetting[]): ConfigSetting[] =>
  settings.filter(({ key }) => !PLAIN.some((one) => one.key === key));

// As the config has it: "true" for a switch that's on.
export const fromText = (setting: ConfigSetting, text: string): SettingValue =>
  setting.type === "boolean" ? text === "true" : text;

// What there is to pick, and which of it can't be from here.
export function optionsOf(plain: PlainSetting, setting: ConfigSetting): { value: string; name: string; refused: boolean }[] {
  const has = setting.type === "boolean" ? ["true", "false"] : setting.choices;
  const now = String(setting.value);
  const named = plain.values.filter(([value]) => has.includes(value));
  // One this page doesn't know, or that the file doesn't say, still shows.
  const others = [...has, now].filter((value, at, all) => all.indexOf(value) === at && !named.some(([one]) => one === value));
  return [...named, ...others.map((value) => [value, value === "" ? "Not set" : value] as const)].map(([value, name]) => ({
    value,
    name,
    refused: value !== now && (!has.includes(value) || setting.refused.includes(fromText(setting, value))),
  }));
}

// Who decides it, if that isn't whoever looks: "Set by Paris".
export function decidedBy(settings: readonly ConfigSetting[], setting: ConfigSetting, writable: boolean): string | null {
  if (setting.fleet !== null) return `Set by ${setting.fleet}`;
  if (setting.locked) return "Only someone at the machine can change it";
  if (!isFixed(setting) || !writable) return null;
  const what = setting.type === "boolean" ? "turn it on" : "change it";
  return byFleet(settings, setting)
    ? `Its fleet can ${what}, or someone at the machine`
    : `Only someone at the machine can ${what}`;
}

// What to heed about it as it's drafted.
export function warningOf(
  settings: readonly ConfigSetting[],
  setting: ConfigSetting,
  draft: Draft,
  byRelay: Said,
): string | null {
  const value = valueIn(draft, setting);
  const problem = value === setting.value ? null : checkValue(setting, value);
  if (problem !== null) return problem;
  const name = (value: SettingValue): string =>
    PLAIN.find(({ key }) => key === setting.key)?.values.find(([one]) => one === String(value))?.[1] ?? String(value);
  if (isOneWay(setting, value)) return `From here you can't set it back to “${name(setting.value)}”.`;
  // What a fleet decides was agreed to there.
  if (setting.fleet !== null) return null;
  const values = Object.fromEntries(settings.map((one) => [one.key, String(valueIn(draft, one))]));
  const more = looser(values, byRelay).find(({ key }) => key === setting.key);
  if (more === undefined) return null;
  return `${more.opens} ${more.byRelay ? "Your relay" : "Hawk"} recommends “${nameOf(more.key, more.recommended)}”.`;
}

// What a profile makes of these settings, and what it can't change from here,
// by name.
export function filled(
  profile: Profile,
  settings: readonly ConfigSetting[],
  byRelay: Said,
): { draft: Record<string, SettingValue>; left: string[] } {
  const draft: Record<string, SettingValue> = {};
  const left: string[] = [];
  for (const [key, text] of Object.entries(settingsOf(profile, byRelay))) {
    const setting = settings.find((one) => one.key === key);
    if (setting === undefined) continue;
    const value = fromText(setting, text);
    const stays = value !== setting.value && (isFixed(setting) || setting.refused.includes(value) || checkValue(setting, value) !== null);
    draft[key] = stays ? setting.value : value;
    // As System says nothing where there are no terminals.
    if (stays && (key !== "shell.system" || draft["shell.enabled"] === true)) {
      left.push(CHOICES.find((choice) => choice.key === key)!.label);
    }
  }
  return { draft, left };
}

// The profile a machine is as, with what's drafted.
export const profileIn = (settings: readonly ConfigSetting[], draft: Draft, byRelay: Said): Profile | undefined =>
  profileOf(Object.fromEntries(settings.map((one) => [one.key, String(valueIn(draft, one))])), byRelay);
