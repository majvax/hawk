// What a fleet says of its machines' settings, to change with one signature.
import { type JSX, useEffect, useState } from "react";

import { getRecommended } from "../api.js";
import { FLEET_SETTINGS, inherited, others, profileSaid, saidOf, valueName, withProfile, withSetting } from "../fleetSettings.js";
import type { Said } from "../recommended.js";
import { type Fleet, type Settings, loosens, writeSettings } from "../security/fleet.js";
import type { Made } from "../security/lists.js";
import { ProfilePicker } from "./ProfilePicker.js";
import { TakesAnother } from "./Proposals.js";

const NOTHING = "";

export function FleetSettings({
  fleet,
  id,
  mayChange,
  mayLoosen,
  me,
  busy,
  onSave,
}: {
  fleet: Fleet;
  id: string;
  mayChange: boolean;
  mayLoosen: boolean;
  me: string;
  busy: boolean;
  onSave: (settings: string) => Promise<Made | null>;
}): JSX.Element {
  const now: Settings = fleet.fleets.get(id)?.settings ?? new Map();
  const [draft, setDraft] = useState<Settings | null>(null);
  const settings = draft ?? now;
  const [byRelay, setByRelay] = useState<Said>({});
  // Without it, Hawk's own recommendations still fill them in.
  useEffect(() => {
    getRecommended().then(setByRelay, () => {});
  }, []);
  const changes = saidOf(fleet, id, now, settings);
  const refused = loosens(settings, now) && !mayLoosen;
  const unknown = others(settings);

  const save = async (): Promise<void> => {
    if ((await onSave(writeSettings(settings))) !== null) setDraft(null);
  };

  return (
    <div className="block" role="region" aria-label="Settings">
      <div className="block-head">
        <span className="label">Settings</span>
        <span className="num faint">{now.size}</span>
      </div>
      <span className="field-hint">
        For every machine in it, also those added later. What a fleet inside says counts more there, and what isn't set is
        each machine's own.
      </span>
      {mayChange && (
        <div className="field">
          <span className="label faint">What they're for</span>
          <ProfilePicker
            value={profileSaid(settings, byRelay)?.name}
            none="Each fills some of these in, to look at before you save."
            disabled={busy}
            onPick={(profile) => profile !== undefined && setDraft(withProfile(settings, profile, byRelay))}
          />
        </div>
      )}
      {FLEET_SETTINGS.map(({ name, settings: rows }) => (
        <div key={name} className="config-list">
          <span className="label faint">{name}</span>
          {rows.map(({ key, label, hint, values, looser, forGood }) => {
            const value = settings.get(key)?.value ?? NOTHING;
            const above = inherited(fleet, id, key);
            const known = value === NOTHING || values.some(([one]) => one === value);
            return (
              <div key={key} className="config-row">
                <label className="config-name" htmlFor={`fleet-${key}`}>
                  {label}
                </label>
                <select
                  id={`fleet-${key}`}
                  className="select"
                  value={value}
                  disabled={!mayChange || busy}
                  onChange={(event) => setDraft(withSetting(settings, key, event.target.value === NOTHING ? null : event.target.value))}
                >
                  <option value={NOTHING}>
                    {above === null ? "Each machine's own" : `As in ${above.from}: ${valueName(key, above.value)}`}
                  </option>
                  {!known && <option value={value}>{value}</option>}
                  {values.map(([one, text]) => (
                    <option key={one} value={one} disabled={one === looser && !mayLoosen && now.get(key)?.value !== one}>
                      {text}
                    </option>
                  ))}
                </select>
                <span className="field-hint">
                  {hint}
                  {forGood === true && `${hint === undefined ? "" : ". "}Only someone at each machine can set it back`}
                </span>
              </div>
            );
          })}
        </div>
      ))}
      {unknown.length > 0 && (
        <span className="field-hint">Also set, by a newer Hawk: {unknown.map((key) => `${key} = ${settings.get(key)?.value}`).join(", ")}.</span>
      )}
      {changes.length > 0 && (
        <div className="signs" role="status">
          {changes.map(({ text, kind }) => (
            <p key={text} className={kind === "" ? "prose" : "prose warn"}>
              {text}
              {kind === "looser" && " This can let people do more. Machines that keep that to themselves don't take it, and those that wait do later."}
              {kind === "for good" && " Going back takes someone at each of them."}
            </p>
          ))}
        </div>
      )}
      <TakesAnother fleet={fleet} me={me} when={changes.length > 0 && !refused && loosens(settings, now)} />
      {refused && <span className="warn">Letting people do more takes “Loosen settings”, which you don't have here.</span>}
      {mayChange && (
        <div className="form-row tight">
          <button type="button" className="btn btn-primary" disabled={busy || changes.length === 0 || refused} onClick={() => void save()}>
            {busy ? "Signing…" : "Save the settings"}
          </button>
          <button type="button" className="btn btn-ghost" disabled={busy || changes.length === 0} onClick={() => setDraft(null)}>
            Discard
          </button>
        </div>
      )}
    </div>
  );
}
