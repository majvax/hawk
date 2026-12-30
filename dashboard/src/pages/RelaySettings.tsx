import { type FormEvent, type JSX, useCallback, useEffect, useState } from "react";

import { changeAccountLimits, changeRelaySettings, getAccountLimits, getRelaySettings } from "../api.js";
import { OFF, ON, type RelaySetting, type RelaySettings, deletes, withAddress } from "../relaySettings.js";
import { ConfirmButton, Segmented } from "../ui.js";

// What this relay is set to, a section for each part. The relay says what
// there is, so a new setting shows up here by itself.
export function RelaySettingsSections({
  run,
}: {
  // Does it, and shows what went wrong.
  run: (action: () => Promise<unknown>) => () => Promise<void>;
}): JSX.Element {
  const [all, setAll] = useState<RelaySettings | null>(null);
  const refresh = useCallback(async (): Promise<void> => setAll(await getRelaySettings()), []);
  useEffect(() => {
    void run(refresh)();
    // `run` is new on every render of the page.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [refresh]);

  const set = (id: string, value: string | null): void =>
    void run(async () => setAll(await changeRelaySettings({ [id]: value })))();

  return (
    <>
      {all?.parts.map(({ name, about }) => (
        <section key={name} className="section" aria-label={name}>
          <div className="section-aside">
            <h2>{name}</h2>
            <p>{about}</p>
          </div>
          <div className="section-main">
            {all.settings
              .filter((setting) => setting.part === name)
              .map((setting) => (
                // Another value from the relay starts the field over.
                <Setting
                  key={`${setting.id} ${setting.value}`}
                  setting={setting}
                  address={all.address}
                  onSet={(value) => set(setting.id, value)}
                />
              ))}
          </div>
        </section>
      ))}
    </>
  );
}

// What one account can take up, where it isn't what everyone may.
export function AccountLimits({
  user,
  run,
}: {
  user: number;
  run: (action: () => Promise<unknown>) => () => Promise<void>;
}): JSX.Element {
  const [limits, setLimits] = useState<RelaySetting[] | null>(null);
  useEffect(() => {
    void run(async () => setLimits(await getAccountLimits(user)))();
    // `run` is new on every render of the page.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [user]);
  if (limits === null) return <p className="muted">Loading…</p>;
  return (
    <div className="account-limits">
      {limits.map((limit) => (
        <Setting
          key={`${limit.id} ${limit.value} ${limit.changed}`}
          setting={limit}
          address={null}
          own
          onSet={(value) => void run(async () => setLimits(await changeAccountLimits(user, { [limit.id]: value })))()}
        />
      ))}
    </div>
  );
}

function Setting({
  setting,
  address,
  own = false,
  onSet,
}: {
  setting: RelaySetting;
  own?: boolean; // one account's, `start` being everyone's
  address: string | null;
  // Null for what it was before anybody changed it.
  onSet: (value: string | null) => void;
}): JSX.Element {
  const { label, hint, kind, value, start, changed, may } = setting;
  return (
    <div className="field setting">
      {kind.type === "switch" ? (
        <label className="check">
          <input
            type="checkbox"
            checked={value === ON}
            disabled={!may}
            onChange={(e) => onSet(e.target.checked ? ON : OFF)}
          />
          {label}
        </label>
      ) : (
        <span className="label">{label}</span>
      )}
      {kind.type === "choice" && (
        <Segmented label={label} options={kind.options} value={value} disabled={!may} onChange={onSet} />
      )}
      {(kind.type === "number" || kind.type === "networks") && (
        <Typed setting={setting} address={address} onSet={onSet} />
      )}
      {hint !== "" && !own && <span className="field-hint">{hint}</span>}
      {changed && (
        <span className="field-hint setting-changed">
          {own ? `Its own. Everyone's: ${start}.` : `Changed here. Before: ${start}.`}
          {may && (
            <ConfirmButton small plain confirmLabel="Set it back" onConfirm={() => onSet(null)}>
              {own ? "Same as everyone" : "Undo"}
            </ConfirmButton>
          )}
        </span>
      )}
    </div>
  );
}

function Typed({
  setting,
  address,
  onSet,
}: {
  setting: RelaySetting;
  address: string | null;
  onSet: (value: string) => void;
}): JSX.Element {
  const { label, kind, value, may } = setting;
  const [text, setText] = useState(value);
  const same = text.trim() === value;
  const save = (event: FormEvent): void => {
    event.preventDefault();
    if (!same && !deletes(setting, text.trim())) onSet(text);
  };
  return (
    <form className="setting-typed" onSubmit={save}>
      {kind.type === "number" ? (
        <>
          <input
            className="input num"
            type="number"
            inputMode="numeric"
            aria-label={label}
            required
            min={kind.least}
            max={kind.most}
            value={text}
            disabled={!may}
            onChange={(e) => setText(e.target.value)}
          />
          <span className="muted">
            {kind.unit}
            {text.trim() === "0" && kind.zero !== null && ` · ${kind.zero.toLowerCase()}`}
          </span>
        </>
      ) : (
        <input
          className="input setting-networks"
          aria-label={label}
          placeholder="None. For example 192.168.1.0/24, 203.0.113.9"
          value={text}
          disabled={!may}
          onChange={(e) => setText(e.target.value)}
        />
      )}
      {kind.type === "networks" && may && address !== null && !text.includes(address) && setting.id.includes("dashboard") && (
        <button type="button" className="btn btn-sm" onClick={() => setText(withAddress(text, address))}>
          Add yours, {address}
        </button>
      )}
      {!same &&
        (deletes(setting, text.trim()) ? (
          <ConfirmButton small confirmLabel="Delete what's over it" onConfirm={() => onSet(text)}>
            Save
          </ConfirmButton>
        ) : (
          <button type="submit" className="btn btn-sm btn-primary">
            Save
          </button>
        ))}
    </form>
  );
}
