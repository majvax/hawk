// What someone may do on a machine: a ready-made set to start from, and a
// tick for each thing.
import type { JSX } from "react";

import { type Permission, SECTIONS, SETS, fitting, ticked } from "../permissions.js";
import type { Feature } from "../protocol.js";
import { Permissions } from "../security/fleet.js";

export function PermissionPicker({
  value,
  onChange,
  fits,
}: {
  value: readonly string[];
  onChange: (next: string[]) => void;
  // Whether the machine has a part: what's about the others isn't shown.
  fits: (feature: Feature) => boolean;
}): JSX.Element {
  const has = new Permissions(new Set(value));
  const offered = SETS.map((set) => ({ ...set, permissions: fitting(set.permissions, fits) }));
  const isSet = (permissions: string[]): boolean =>
    permissions.length === value.length && permissions.every((permission) => value.includes(permission));
  return (
    <div className="permissions">
      <div className="seg" role="group" aria-label="Start from">
        {offered
          .filter(({ permissions }) => permissions.length > 0)
          .map(({ name, permissions }) => (
            <button key={name} type="button" aria-pressed={isSet(permissions)} onClick={() => onChange(permissions)}>
              {name}
            </button>
          ))}
      </div>
      <div className="permission-sections">
        {SECTIONS.filter(({ feature }) => feature === undefined || fits(feature)).map(({ name, ticks }) => (
          <fieldset key={name}>
            <legend className="label faint">{name}</legend>
            {ticks.map(({ id, label, hint }) => (
              <label key={id} className="check permission">
                <input
                  type="checkbox"
                  checked={has.has(id)}
                  onChange={(event) => onChange(ticked(value, id as Permission, event.target.checked))}
                />
                <span>
                  {label}
                  {hint !== undefined && <span className="field-hint">{hint}</span>}
                </span>
              </label>
            ))}
          </fieldset>
        ))}
      </div>
    </div>
  );
}
