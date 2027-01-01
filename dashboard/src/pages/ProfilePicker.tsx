// What a machine is for (recommended.ts): it fills its settings in, to be
// looked at and changed before anything is saved.
import type { JSX } from "react";

import { PROFILES, type Profile, profileNamed } from "../recommended.js";
import { Segmented } from "../ui.js";

// Those it can be, with what it's otherwise called when it's none of them.
export function ProfilePicker({
  value,
  more = [],
  none = "Settings of its own.",
  disabled = false,
  onPick,
}: {
  value: string | undefined;
  more?: readonly (readonly [string, string])[];
  none?: string;
  disabled?: boolean;
  onPick: (profile: Profile | undefined, name: string) => void;
}): JSX.Element {
  return (
    <div className="profile">
      <Segmented
        label="What it's for"
        options={[...more, ...PROFILES.map(({ name, label }) => [name, label] as const)]}
        value={value ?? ""}
        disabled={disabled}
        onChange={(name) => onPick(profileNamed(name), name)}
      />
      <span className="field-hint">{(value === undefined ? undefined : profileNamed(value)?.about) ?? none}</span>
    </div>
  );
}
