// The relay's settings (relay/src/settings.rs). The relay says what there is,
// what each can be and what it's called; this is only for showing them.

export type SettingKind =
  | { type: "switch" }
  | { type: "choice"; options: readonly (readonly [value: string, name: string])[] }
  | { type: "number"; least: number; most: number; unit: string; zero: string | null } // what 0 means
  | { type: "networks" }; // by commas

export interface RelaySetting {
  id: string; // "keeping.activity"
  part: string; // "Keeping"
  label: string;
  hint: string;
  kind: SettingKind;
  value: string;
  shown: string; // "90 days"
  start: string; // what it is until somebody changes it, likewise
  changed: boolean;
  may: boolean; // whether this account may change it
}

export interface RelaySettings {
  parts: { name: string; about: string }[];
  settings: RelaySetting[];
  address: string | null; // this browser's, as the relay sees it
}

export const ON = "on";
export const OFF = "off";

// Whether going to `value` deletes some of what's kept, so it's asked twice.
export function deletes({ part, value, kind }: RelaySetting, to: string): boolean {
  if (part !== "Keeping" || kind.type !== "number" || kind.unit === "hours") return false;
  const kept = (text: string): number => (text === "0" && kind.zero !== null ? Infinity : Number(text));
  return kept(to) < kept(value);
}

// A list with one more on it.
export const withAddress = (list: string, address: string): string => {
  const entries = list.split(",").map((entry) => entry.trim());
  return [...new Set([...entries, address])].filter((entry) => entry !== "").join(", ");
};
