// Giving one person access to one machine, or to several alike: whose account,
// what they may do and for how long. Each machine's is a change of its own to
// the fleet's list, signed here.
import { type FormEvent, type JSX, type ReactNode, useState } from "react";

import { mostAt } from "../groups.js";
import { firstSet } from "../permissions.js";
import { type Feature, type Machine, hasFeature } from "../protocol.js";
import { toBase64 } from "../security/crypto.js";
import { type Fleet, Permissions, type Place } from "../security/fleet.js";
import type { Identity } from "../security/keys.js";
import { type Made, type Share, newId, share, shareFields, sharesOf, unixSeconds } from "../security/lists.js";
import { Alert, errorMessage } from "../ui.js";
import { FOR_GOOD, HowLong, KeyChanged, KeyChangedError, type Limits, StartLater, asItIs, limitsOf, recipient } from "./People.js";
import { PermissionPicker } from "./PermissionPicker.js";
import { TakesAnother } from "./Proposals.js";

export interface Target {
  id: string;
  name: string;
  // Not there if it isn't in this account's list.
  machine: Machine | undefined;
}

// How many are listed before there's something to find them by.
const SHOWN = 50;

export function ShareForm({
  fleet,
  identity,
  targets,
  before,
  person,
  already,
  children,
  onChanged,
  onDone,
}: {
  fleet: Fleet;
  identity: Identity;
  // More than one are to choose from.
  targets: Target[];
  // What it's in place of.
  before?: Share | undefined;
  // Their address, if that's not to be asked.
  person?: string | undefined;
  // What groups give them there.
  already?: Permissions | undefined;
  // Beside the button.
  children?: ReactNode;
  // Reads the list again.
  onChanged: () => Promise<void>;
  onDone: (made: Made) => void;
}): JSX.Element {
  const [email, setEmail] = useState(person ?? before?.address ?? "");
  const [chosen, setChosen] = useState<string[]>(targets.length === 1 ? [targets[0]!.id] : []);
  const [permissions, setPermissions] = useState<string[] | null>(before?.permissions ?? null);
  const [term, setTerm] = useState(before === undefined ? FOR_GOOD : asItIs(before));
  const [once, setOnce] = useState(before?.once ?? false);
  const [error, setError] = useState<string | null>(null);
  const [keyChange, setKeyChange] = useState<KeyChangedError["change"] | null>(null);
  const [busy, setBusy] = useState(false);
  const me = toBase64(identity.publicKey);
  const on = targets.filter(({ id }) => chosen.includes(id));
  // One that isn't known has what there is.
  const fits = (feature: Feature): boolean =>
    (on.length === 0 ? targets : on).some(({ machine }) => machine === undefined || hasFeature(machine, feature));
  const most = fleet.owner === me || on.length === 0 ? undefined : mostAt(fleet, me, on.map(({ id }): Place => `machine:${id}`), unixSeconds());
  const may = permissions ?? firstSet(fits, most);

  // Whose key it is doesn't matter yet: the owner has no share.
  const another = ((): boolean => {
    if (email.trim() === "") return false;
    try {
      const limits = limitsOf(term, unixSeconds());
      return on.some(({ id: machine }) => {
        const was = before ?? sharesOf(fleet, machine).find((share) => share.address === email.trim().toLowerCase());
        const { id, person, address } = was ?? { id: "new", person: fleet.owner, address: email.trim() };
        const fields = shareFields(fleet, { id, person, address, machine, ...limits, permissions: may, once });
        return fleet.allows(me, "share", fields, unixSeconds()) === "with another";
      });
    } catch {
      return false;
    }
  })();

  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setError(null);
    let limits: Limits;
    try {
      limits = limitsOf(term, unixSeconds());
      if (may.length === 0) throw new Error("choose what they may do");
      if (on.length === 0) throw new Error("choose at least one machine");
    } catch (caught) {
      setError(errorMessage(caught));
      return;
    }
    setBusy(true);
    const left = [...on];
    let made: Made = "made";
    try {
      const to = await recipient(email);
      if (to.person === fleet.owner) throw new Error("that's the fleet's owner, who may do everything already");
      const given = new Permissions(new Set(may));
      for (const { id: machine, name } of on) {
        // One share for each person on each machine: another takes its place.
        const was = before ?? sharesOf(fleet, machine).find((share) => share.address === to.address);
        const id = was?.id ?? newId();
        const covers = new Set<Place>([`machine:${machine}`]);
        const now = unixSeconds();
        if (!fleet.gives(me, "access.share", id, [was && fleet.groups.get(was.id), { permissions: given, covers }], now, limits.until)) {
          throw new Error(`that's more than you have on ${name} yourself, or for longer`);
        }
        if ((await share(identity, fleet, { id, machine, ...to, ...limits, permissions: may, once })) === "proposed") made = "proposed";
        left.shift();
      }
    } catch (caught) {
      if (caught instanceof KeyChangedError) setKeyChange(caught.change);
      const some = on.length - left.length;
      setError(some === 0 ? errorMessage(caught) : `Done for ${some} of ${on.length} machines; not for those still ticked: ${errorMessage(caught)}`);
      setChosen(left.map(({ id }) => id));
      if (some > 0) await onChanged();
      setBusy(false);
      return;
    }
    await onChanged();
    setBusy(false);
    onDone(made);
  };

  return (
    <form className="share-form" onSubmit={(event) => void submit(event)}>
      {person === undefined && before === undefined && (
        <label className="field share-email">
          <span className="label faint">Their account's email</span>
          <input
            className="input"
            type="email"
            placeholder="name@example.com"
            value={email}
            onChange={(event) => setEmail(event.target.value)}
            required
          />
        </label>
      )}
      {targets.length > 1 && <Targets targets={targets} chosen={chosen} onChange={setChosen} />}
      <div className="field">
        <span className="label faint">What they may do</span>
        <PermissionPicker value={may} onChange={setPermissions} fits={fits} most={most} />
        {may.length > 0 && already?.includes(new Permissions(new Set(may))) === true && (
          <span className="field-hint">Their groups give them all of this already. Shared too, they keep it if they leave those.</span>
        )}
      </div>
      <div className="form-row">
        <HowLong term={term} onChange={setTerm} />
      </div>
      <div className="form-row tight">
        <StartLater term={term} onChange={setTerm} />
        <label className="check">
          <input type="checkbox" checked={once} onChange={(event) => setOnce(event.target.checked)} />
          One visit only
        </label>
      </div>
      <TakesAnother fleet={fleet} me={me} when={another} />
      {error !== null && <Alert>{error}</Alert>}
      {keyChange !== null && (
        <KeyChanged
          change={keyChange}
          onDone={(trusted) => {
            setKeyChange(null);
            if (trusted) setError(null);
          }}
        />
      )}
      <div className="form-row tight">
        <button type="submit" className="btn btn-primary" disabled={busy || on.length === 0}>
          {busy ? "Signing…" : before === undefined ? "Share" : "Save"}
        </button>
        {children}
      </div>
    </form>
  );
}

function Targets({
  targets,
  chosen,
  onChange,
}: {
  targets: Target[];
  chosen: string[];
  onChange: (next: string[]) => void;
}): JSX.Element {
  const [text, setText] = useState("");
  const wanted = text.trim().toLowerCase();
  const found = targets.filter(({ id, name }) => chosen.includes(id) || name.toLowerCase().includes(wanted));
  return (
    <div className="field" role="group" aria-label="On which machines">
      <span className="label faint">On which machines</span>
      {targets.length > 10 && (
        <input
          className="input"
          type="search"
          aria-label="Find a machine"
          placeholder="Find a machine"
          value={text}
          onChange={(event) => setText(event.target.value)}
        />
      )}
      <div className="scripts-machines">
        {found.slice(0, SHOWN).map(({ id, name }) => (
          <label key={id} className="check">
            <input
              type="checkbox"
              checked={chosen.includes(id)}
              onChange={(event) => onChange(event.target.checked ? [...chosen, id] : chosen.filter((other) => other !== id))}
            />
            <span className="truncate">{name}</span>
          </label>
        ))}
        {found.length > SHOWN && <span className="faint">{found.length - SHOWN} more: type a name.</span>}
      </div>
    </div>
  );
}
