// The owner's tabs on a machine: who it's shared with, and the machine
// itself (name, key, removal).
//
// Every share is a change to the fleet's list that the owner's browser signs,
// and taking one back too: the machine reads that list itself, so the relay
// can't let anyone in. A recipient's key is pinned the first time it's seen
// here, and a different key later is refused until the owner has checked it
// with them.
import { type FormEvent, type JSX, useCallback, useEffect, useRef, useState } from "react";

import { describeLimits, fleets, lookupUserKey, renameMachine } from "../api.js";
import { SETS, fitting, may, summary } from "../permissions.js";
import { fingerprint, fromBase64 } from "../security/crypto.js";
import { type EnrollmentCheck, checkEnrollment } from "../security/e2e.js";
import type { Fleet } from "../security/fleet.js";
import type { Identity } from "../security/keys.js";
import { type PinStatus, checkContact, trustContact } from "../security/keystore.js";
import { type Share, addMachine, newId, readList, removeMachine, share, sharesOf, unshare } from "../security/lists.js";
import { type Feature, type Machine, hasFeature } from "../protocol.js";
import { Alert, ConfirmButton, Tag, errorMessage } from "../ui.js";
import { PermissionPicker } from "./PermissionPicker.js";

// "same": as it was, for a share that's changed.
type Duration = "same" | "forever" | "30m" | "1h" | "2h" | "8h" | "1d" | "1w" | "until";

const DURATIONS: [Duration, string][] = [
  ["forever", "Until revoked"],
  ["30m", "For 30 minutes"],
  ["1h", "For 1 hour"],
  ["2h", "For 2 hours"],
  ["8h", "For 8 hours"],
  ["1d", "For 1 day"],
  ["1w", "For 1 week"],
  ["until", "Until a set time…"],
];

const DURATION_SECONDS: Record<Exclude<Duration, "same" | "forever" | "until">, number> = {
  "30m": 30 * 60,
  "1h": 60 * 60,
  "2h": 2 * 60 * 60,
  "8h": 8 * 60 * 60,
  "1d": 24 * 60 * 60,
  "1w": 7 * 24 * 60 * 60,
};

// A <input type="datetime-local"> value (local time) as unix seconds.
function fromLocalInput(value: string): number | null {
  const millis = new Date(value).getTime();
  return Number.isNaN(millis) ? null : Math.floor(millis / 1000);
}

// A recipient whose key isn't the one first seen for them.
interface KeyChange {
  email: string;
  publicKey: string;
  pinned: string; // fingerprints
  current: string;
}

class KeyChangedError extends Error {
  constructor(readonly change: KeyChange) {
    super(`${change.email}'s key changed since you first shared with them`);
  }
}

// The account's address and key, if the key is the one pinned for them.
async function recipient(email: string): Promise<{ person: string; address: string }> {
  const target = await lookupUserKey(email);
  if (target.publicKey === null) {
    throw new Error("that account hasn't set up its key yet; ask them to log in once, then share again");
  }
  const key = fromBase64(target.publicKey);
  const pin = await checkContact(target.email, key);
  if (pin.kind === "changed") {
    throw new KeyChangedError({
      email: target.email,
      publicKey: target.publicKey,
      pinned: await fingerprint(pin.pinned),
      current: await fingerprint(key),
    });
  }
  return { person: target.publicKey, address: target.email };
}

export function SharingPanel({ machine, identity }: { machine: Machine; identity: Identity }): JSX.Element {
  const fits = (feature: Feature): boolean => hasFeature(machine, feature);
  const firstSet = fitting(SETS[hasFeature(machine, "screen") ? 0 : 2]?.permissions ?? [], fits);
  const [fleet, setFleet] = useState<Fleet | null>(null);
  // Those for one visit that had it.
  const [used, setUsed] = useState<string[]>([]);
  const [editing, setEditing] = useState<Share | null>(null);
  const [email, setEmail] = useState("");
  const [permissions, setPermissions] = useState<string[]>(firstSet);
  const [duration, setDuration] = useState<Duration>("forever");
  const [until, setUntil] = useState("");
  const [startLater, setStartLater] = useState(false);
  const [startAt, setStartAt] = useState("");
  const [once, setOnce] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [keyChange, setKeyChange] = useState<KeyChange | null>(null);
  const [busy, setBusy] = useState(false);
  const formRef = useRef<HTMLFormElement>(null);
  const shares = fleet === null ? null : sharesOf(fleet, machine.id);

  const refresh = useCallback(async (): Promise<void> => {
    if (machine.fleet === null) return;
    try {
      const [list, all] = await Promise.all([readList(identity, machine.fleet), fleets()]);
      setFleet(list.fleet);
      setUsed(all.find(({ id }) => id === machine.fleet)?.used ?? []);
    } catch (caught) {
      setError(errorMessage(caught));
    }
  }, [identity, machine.fleet]);

  useEffect(() => {
    void refresh();
    // Shares get used up, and are changed on other devices.
    const timer = window.setInterval(() => void refresh(), 30_000);
    return () => window.clearInterval(timer);
  }, [refresh]);

  const run = async (action: (fleet: Fleet) => Promise<unknown>): Promise<boolean> => {
    if (fleet === null) return false;
    setError(null);
    setBusy(true);
    try {
      await action(fleet);
      await refresh();
      return true;
    } catch (caught) {
      if (caught instanceof KeyChangedError) setKeyChange(caught.change);
      setError(errorMessage(caught));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const reset = (): void => {
    setEditing(null);
    setEmail("");
    setPermissions(firstSet);
    setDuration("forever");
    setStartLater(false);
    setOnce(false);
  };

  // Opens the form with a share's terms.
  const edit = (share: Share): void => {
    setEditing(share);
    setEmail(share.address);
    setPermissions(share.permissions);
    setDuration("same");
    setStartLater(false);
    setOnce(share.once);
    formRef.current?.scrollIntoView({ block: "nearest" });
  };

  const trustNewKey = async (change: KeyChange): Promise<void> => {
    await trustContact(change.email, fromBase64(change.publicKey), true);
    setKeyChange(null);
    setError(null);
  };

  const submitShare = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    const startsAt = startLater ? fromLocalInput(startAt) : null;
    const begins = startsAt ?? Math.floor(Date.now() / 1000);
    const limits = ((): Pick<Share, "from" | "until"> => {
      switch (duration) {
        case "same":
          return { from: startLater ? startsAt : (editing?.from ?? null), until: editing?.until ?? null };
        case "forever":
          return { from: startsAt, until: null };
        case "until":
          return { from: startsAt, until: fromLocalInput(until) };
        default:
          return { from: startsAt, until: begins + DURATION_SECONDS[duration] };
      }
    })();
    // An unreadable date must not quietly become "now" or "until revoked".
    if ((startLater && startsAt === null) || (duration === "until" && limits.until === null)) {
      setError("enter a valid date and time");
      return;
    }
    if (limits.until !== null && limits.until <= Math.max(limits.from ?? 0, Date.now() / 1000)) {
      setError("it would be over before it starts: choose a later end");
      return;
    }
    if (permissions.length === 0) {
      setError("tick what they may do");
      return;
    }
    const done = await run(async (fleet) => {
      const to = await recipient(email);
      // One share for each person: another takes its place.
      const before = editing ?? sharesOf(fleet, machine.id).find((share) => share.address === to.address);
      const id = before?.id ?? newId();
      await share(identity, fleet, { id, machine: machine.id, ...to, ...limits, permissions, once });
    });
    if (done) reset();
  };

  // Pushes a temporary share's end back by an hour (from now if it's close).
  const extend = (given: Share): Promise<boolean> => {
    const end = Math.max(given.until ?? 0, Math.floor(Date.now() / 1000));
    return run((fleet) => share(identity, fleet, { ...given, until: end + 3600 }));
  };

  const now = Date.now() / 1000;

  return (
    <div className="pane-body">
      {error !== null && <Alert>{error}</Alert>}
      {keyChange !== null && (
        <div className="block">
          <Alert>
            {keyChange.email}'s key isn't the one you first shared with. It may be a new device or a reset account,
            or someone between you and them. Compare fingerprints with them by another channel before trusting it.
          </Alert>
          <div className="keys-compare">
            <span className="label faint">First seen</span>
            <code className="mono fingerprint">{keyChange.pinned}</code>
            <span className="label faint">Now</span>
            <code className="mono fingerprint">{keyChange.current}</code>
          </div>
          <div className="form-row tight">
            <button type="button" className="btn" onClick={() => void trustNewKey(keyChange)}>
              They confirmed the new one: trust it
            </button>
            <button type="button" className="btn btn-ghost" onClick={() => setKeyChange(null)}>
              Not now
            </button>
          </div>
        </div>
      )}

      <div className="block">
        <div className="block-head">
          <span className="label">Shared with</span>
          {shares !== null && <span className="num faint">{shares.length}</span>}
        </div>
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Account</th>
                <th>Key</th>
                <th>Access</th>
                <th>Until</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {shares !== null && shares.length === 0 && (
                <tr>
                  <td colSpan={5} className="muted">
                    Only you. Share it below.
                  </td>
                </tr>
              )}
              {shares?.map((share) => {
                const over = used.includes(share.id) || (share.until !== null && share.until <= now);
                return (
                  <tr key={share.id}>
                    <td>
                      <span className="cell">
                        <span className="truncate">{share.address}</span>
                        {share.from !== null && share.from > now && <Tag tone="idle">Scheduled</Tag>}
                        {over && <Tag tone="idle">Over</Tag>}
                      </span>
                    </td>
                    <td>
                      <RecipientKey email={share.address} publicKey={share.person} />
                    </td>
                    <td title={share.permissions.join(", ")}>{summary(share.permissions, fits)}</td>
                    <td className="num muted">{describeLimits(share) || "until revoked"}</td>
                    <td className="actions">
                      <button type="button" className="btn btn-sm" disabled={busy} onClick={() => edit(share)}>
                        Change
                      </button>
                      {share.until !== null && (
                        <button type="button" className="btn btn-sm" disabled={busy} onClick={() => void extend(share)}>
                          +1 h
                        </button>
                      )}
                      <ConfirmButton
                        small
                        disabled={busy}
                        confirmLabel="Confirm"
                        onConfirm={() => void run((fleet) => unshare(identity, fleet, share))}
                      >
                        Revoke
                      </ConfirmButton>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      </div>

      <form ref={formRef} className="block" onSubmit={(e) => void submitShare(e)}>
        <span className="label">{editing === null ? "Share with someone" : `Change what ${editing.address} may do`}</span>
        <div className="form-row">
          <label className="field">
            <span className="label faint">Account email</span>
            <input
              className="input"
              type="email"
              placeholder="name@example.com"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              disabled={editing !== null}
              required
            />
          </label>
          <label className="field" style={{ flex: "none", minWidth: 170 }}>
            <span className="label faint">For how long</span>
            <select className="select" value={duration} onChange={(e) => setDuration(e.target.value as Duration)}>
              {editing !== null && <option value="same">As it is: {describeLimits({ ...editing, once: false }) || "until revoked"}</option>}
              {DURATIONS.map(([value, label]) => (
                <option key={value} value={value}>
                  {label}
                </option>
              ))}
            </select>
          </label>
          {duration === "until" && (
            <label className="field" style={{ flex: "none", minWidth: 0 }}>
              <span className="label faint">Ends</span>
              <input
                className="input"
                type="datetime-local"
                value={until}
                onChange={(e) => setUntil(e.target.value)}
                required
              />
            </label>
          )}
        </div>
        <div className="form-row tight">
          <label className="check">
            <input type="checkbox" checked={startLater} onChange={(e) => setStartLater(e.target.checked)} />
            Start later
          </label>
          {startLater && (
            <input
              className="input"
              type="datetime-local"
              aria-label="Share starts at"
              value={startAt}
              onChange={(e) => setStartAt(e.target.value)}
              required
            />
          )}
          <label className="check">
            <input type="checkbox" checked={once} onChange={(e) => setOnce(e.target.checked)} />
            One visit only
          </label>
        </div>
        <PermissionPicker value={permissions} onChange={setPermissions} fits={fits} />
        <div className="form-row tight">
          <button type="submit" className="btn btn-primary" disabled={busy || fleet === null}>
            {busy ? "Signing…" : editing === null ? "Share" : "Save"}
          </button>
          {editing !== null && (
            <button type="button" className="btn btn-ghost" onClick={reset}>
              Cancel
            </button>
          )}
        </div>
        <p className="prose" style={{ fontSize: 12 }}>
          They need an account on this relay first. What isn't ticked, the machine refuses, and its config still has
          the last word. Access that runs out ends a live view too; one visit only is over once they leave. Your
          browser signs each share into your fleet's list of changes, and the machine checks the signature itself.
        </p>
      </form>
    </div>
  );
}

// A recipient's key, as this browser knows it: its fingerprint, and whether
// it's the key first seen for them.
function RecipientKey({ email, publicKey }: { email: string; publicKey: string }): JSX.Element {
  const [state, setState] = useState<{ print: string; pin: PinStatus } | null>(null);

  useEffect(() => {
    const key = fromBase64(publicKey);
    void Promise.all([fingerprint(key), checkContact(email, key)]).then(([print, pin]) => setState({ print, pin }));
  }, [email, publicKey]);

  if (state === null) return <span className="faint">…</span>;
  const short = state.print.split(" ").slice(0, 2).join(" ");
  return (
    <span className="cell" title={`Fingerprint ${state.print}`}>
      <code className="mono">{short}</code>
      {state.pin.kind === "changed" ? (
        <Tag tone="err">Changed</Tag>
      ) : state.pin.kind === "known" && state.pin.verified ? (
        <Tag tone="ok">Verified</Tag>
      ) : null}
    </span>
  );
}

export function MachineSettings({
  machine,
  identity,
  enrollmentCheck,
  onRemoved,
}: {
  machine: Machine;
  identity: Identity;
  enrollmentCheck: EnrollmentCheck | undefined;
  onRemoved: () => void;
}): JSX.Element {
  const [name, setName] = useState(machine.name);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);

  const run = async (action: () => Promise<unknown>): Promise<boolean> => {
    setError(null);
    setSaved(false);
    try {
      await action();
      return true;
    } catch (caught) {
      setError(errorMessage(caught));
      return false;
    }
  };

  const submitRename = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    if (await run(() => renameMachine(machine.id, name))) setSaved(true);
  };

  return (
    <div className="pane-body">
      {error !== null && <Alert>{error}</Alert>}
      {saved && <Alert ok>Name saved.</Alert>}

      {machine.fleet === null && <MachineVerification machine={machine} identity={identity} check={enrollmentCheck} />}

      <form className="block" hidden={!may(machine, "machine.rename")} onSubmit={(e) => void submitRename(e)}>
        <span className="label">Name</span>
        <div className="form-row">
          <label className="field">
            <span className="label faint">Display name</span>
            <input
              className="input"
              value={name}
              maxLength={64}
              onChange={(e) => setName(e.target.value)}
              required
            />
          </label>
          <button type="submit" className="btn" disabled={name.trim() === machine.name || name.trim() === ""}>
            Rename
          </button>
        </div>
        <span className="field-hint">Only changes how it's listed here; the host name stays {machine.hostname}.</span>
      </form>

      <div className="block">
        <span className="label">Identity</span>
        <div className="strip" style={{ maxWidth: 520, border: "1px solid var(--line)" }}>
          <div className="metric">
            <span className="label faint">Key storage</span>
            <span className="metric-value">
              <KeyStorage storage={machine.keyStorage} />
            </span>
          </div>
          <div className="metric">
            <span className="label faint">Machine ID</span>
            <span className="metric-value" title={machine.id}>
              {machine.id}
            </span>
          </div>
        </div>
      </div>

      {machine.fleet !== null && <MachineVerification machine={machine} identity={identity} check={enrollmentCheck} />}

      <div className="block" hidden={!machine.owner && machine.fleet !== null}>
        <span className="label">Remove</span>
        <div className="danger-zone" style={{ maxWidth: 720 }}>
          <span className="prose" style={{ fontSize: 12 }}>
            Disconnects {machine.name}, revokes everyone it's shared with, and it needs a new enrollment code to come
            back.
          </span>
          <ConfirmButton
            confirmLabel="Confirm removal"
            onConfirm={() => void run(() => removeMachine(identity, machine)).then((ok) => ok && onRemoved())}
          >
            Remove machine
          </ConfirmButton>
        </div>
      </div>
    </div>
  );
}

// The machine's key, and whether it's in its fleet's list. Everyone trusts
// what the machine signs only through that list, and the machine lets nobody
// in before it's there. The browser that made the enrollment code checks the
// key against it; anywhere else its owner compares fingerprints.
function MachineVerification({
  machine,
  identity,
  check,
}: {
  machine: Machine;
  identity: Identity;
  check: EnrollmentCheck | undefined;
}): JSX.Element | null {
  const [print, setPrint] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // The list has the last word on it, not the relay.
  const { id, fleet, publicKey } = machine;
  useEffect(() => {
    void (async () => {
      const listed = fleet === null ? null : (await readList(identity, fleet)).fleet.machines.get(id)?.key;
      const key = listed === undefined ? null : (listed ?? publicKey);
      setPrint(key === null ? "not in the list" : await fingerprint(fromBase64(key)));
    })().catch((caught: unknown) => setError(errorMessage(caught)));
  }, [identity, id, fleet, publicKey]);

  if (publicKey === null) return null;

  const confirm = async (): Promise<void> => {
    setBusy(true);
    setError(null);
    try {
      if (check !== "confirm") await addMachine(identity, machine);
      else if ((await checkEnrollment(identity, machine, true)) === "mismatch") throw new Error("the key has changed since");
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="block">
      <span className="label">End-to-end encryption</span>
      <div className="keys-compare">
        <span className="label faint">Machine key</span>
        <code className="mono fingerprint">{print ?? "…"}</code>
      </div>
      {error !== null && <Alert>{error}</Alert>}
      {fleet !== null ? (
        <span className="cell">
          <Tag tone="ok">In the fleet</Tag>
          <span className="muted">
            {machine.owner ? "You signed" : "Its owner signed"} this key into the fleet's list; every view is checked
            against it.
          </span>
        </span>
      ) : check === "mismatch" ? (
        <Alert>
          This key doesn't match the enrollment code you made, so it may not be your machine. Don't trust it: remove
          the machine and enroll it again with a new code.
        </Alert>
      ) : (
        <>
          {check === "confirm" ? (
            <p className="prose" style={{ fontSize: 12 }}>
              It's the machine that used your enrollment code. Adding it to your fleet takes a fresh second factor;
              until then nobody has access, you included.
            </p>
          ) : (
            <p className="prose" style={{ fontSize: 12 }}>
              It isn't in your fleet yet, so nobody has access. The browser or app that made its enrollment code adds
              it. From here, first compare this fingerprint with the machine's own: on Windows, the line "machine key
              fingerprint" in <code>C:\ProgramData\HawkAgent\hawk-agent.log</code>; on Linux,{" "}
              <code>sudo hawk-agent fingerprint</code>.
            </p>
          )}
          <div>
            <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void confirm()}>
              {busy ? "Signing…" : check === "confirm" ? "Add it" : "The fingerprints match: add it"}
            </button>
          </div>
        </>
      )}
    </div>
  );
}

// Where the machine keeps the key it authenticates with, as it reports it.
export function KeyStorage({ storage }: { storage: Machine["keyStorage"] }): JSX.Element {
  if (storage === null) {
    return (
      <Tag tone="err" title="Enrolled before key-based authentication; remove and enroll it again">
        Re-enroll needed
      </Tag>
    );
  }
  return storage === "tpm" ? (
    <span title="Its key lives in the TPM and can't be copied off the machine">TPM</span>
  ) : (
    <span title="No usable TPM: its key is in the Windows software key store">Software</span>
  );
}
