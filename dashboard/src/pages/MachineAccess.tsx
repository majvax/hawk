// Two tabs of a machine: who it's shared with, and the machine
// itself (name, key, removal).
//
// Every share is a change to the fleet's list that whoever gives it signs,
// and taking one back too: the machine reads that list itself, so the relay
// can't let anyone in. A recipient's key is pinned the first time it's seen
// here, and a different key later is refused until it has been checked with
// them.
import { type FormEvent, type JSX, useCallback, useEffect, useRef, useState } from "react";

import { describeLimits, fleets, renameMachine } from "../api.js";
import { pathOf, reaching, treeOf } from "../groups.js";
import { firstSet as firstSetFor, may, permissionsOf, summary } from "../permissions.js";
import { fingerprint, fromBase64, toBase64 } from "../security/crypto.js";
import { type EnrollmentCheck, checkEnrollment } from "../security/e2e.js";
import { type Fleet, Permissions, type Place } from "../security/fleet.js";
import type { Identity } from "../security/keys.js";
import {
  type Made,
  type Share,
  addMachine,
  change,
  newId,
  readList,
  removeMachine,
  share,
  shareFields,
  sharesOf,
  unixSeconds,
  unshare,
} from "../security/lists.js";
import { type Feature, type Machine, hasFeature } from "../protocol.js";
import { Alert, ConfirmButton, Tag, errorMessage } from "../ui.js";
import {
  FOR_GOOD,
  HowLong,
  KeyChanged,
  KeyChangedError,
  type Limits,
  RecipientKey,
  StartLater,
  asItIs,
  limitsOf,
  recipient,
} from "./People.js";
import { OwnPermissions } from "./OwnPermissions.js";
import { PermissionPicker } from "./PermissionPicker.js";
import { Proposals, ProposedNote, TakesAnother } from "./Proposals.js";
import { Waiting } from "./Waiting.js";

export function SharingPanel({ machine, identity }: { machine: Machine; identity: Identity }): JSX.Element {
  const fits = (feature: Feature): boolean => hasFeature(machine, feature);
  const firstSet = firstSetFor(fits);
  const [fleet, setFleet] = useState<Fleet | null>(null);
  // Those for one visit that had it.
  const [used, setUsed] = useState<string[]>([]);
  const [editing, setEditing] = useState<Share | null>(null);
  const [email, setEmail] = useState("");
  const [permissions, setPermissions] = useState<string[]>(firstSet);
  const [term, setTerm] = useState(FOR_GOOD);
  const [once, setOnce] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [keyChange, setKeyChange] = useState<KeyChangedError["change"] | null>(null);
  const [busy, setBusy] = useState(false);
  const [proposed, setProposed] = useState(false);
  const formRef = useRef<HTMLFormElement>(null);
  const shares = fleet === null ? null : sharesOf(fleet, machine.id);
  const place: Place = `machine:${machine.id}`;
  const me = toBase64(identity.publicKey);
  const sharing = may(machine, "access.share");
  // What they may give at most: what they have, if that isn't everything.
  const most = machine.owner ? undefined : permissionsOf(machine);
  const groups = fleet === null ? [] : reaching(fleet, place);
  const mayChange = (share: Share): boolean =>
    fleet?.gives(me, "access.share", share.id, [fleet.groups.get(share.id)], unixSeconds(), unixSeconds()) === true;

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

  const run = async (action: (fleet: Fleet) => Promise<Made>): Promise<boolean> => {
    if (fleet === null) return false;
    setError(null);
    setProposed(false);
    setBusy(true);
    try {
      setProposed((await action(fleet)) === "proposed");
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
    setTerm(FOR_GOOD);
    setOnce(false);
  };

  // Opens the form with a share's terms.
  const edit = (share: Share): void => {
    setEditing(share);
    setEmail(share.address);
    setPermissions(share.permissions);
    setTerm(asItIs(share));
    setOnce(share.once);
    formRef.current?.scrollIntoView({ block: "nearest" });
  };

  const submitShare = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    let limits: Limits;
    try {
      limits = limitsOf(term, unixSeconds());
    } catch (caught) {
      setError(errorMessage(caught));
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
      const given = { permissions: new Permissions(new Set(permissions)), covers: new Set<Place>([place]) };
      if (!fleet.gives(me, "access.share", id, [before && fleet.groups.get(before.id), given], unixSeconds(), limits.until)) {
        throw new Error("that's more than you have here yourself, or for longer");
      }
      return share(identity, fleet, { id, machine: machine.id, ...to, ...limits, permissions, once });
    });
    if (done) reset();
  };

  // Pushes a temporary share's end back by an hour (from now if it's close).
  const extend = (given: Share): Promise<boolean> => {
    const end = Math.max(given.until ?? 0, Math.floor(Date.now() / 1000));
    return run((fleet) => share(identity, fleet, { ...given, until: end + 3600 }));
  };

  const changed = async (kind: string, fields: [string, string][]): Promise<Made | null> =>
    (await run((fleet) => change(identity, fleet.id, kind, fields))) ? "made" : null;

  const now = Date.now() / 1000;
  // Whose key it is doesn't matter yet: the owner has no share.
  const another = ((): boolean => {
    if (fleet === null || email.trim() === "") return false;
    try {
      const before = editing ?? sharesOf(fleet, machine.id).find((share) => share.address === email.trim().toLowerCase());
      const to = before ?? { id: "new", person: fleet.owner, address: email.trim() };
      const limits = limitsOf(term, unixSeconds());
      const { id, person, address } = to;
      const fields = shareFields(fleet, { id, person, address, machine: machine.id, ...limits, permissions, once });
      return fleet.allows(me, "share", fields, unixSeconds()) === "with another";
    } catch {
      return false;
    }
  })();

  return (
    <div className="pane-body">
      {error !== null && <Alert>{error}</Alert>}
      {proposed && <ProposedNote where="here and under Fleets" />}
      {keyChange !== null && (
        <KeyChanged
          change={keyChange}
          onDone={(trusted) => {
            setKeyChange(null);
            if (trusted) setError(null);
          }}
        />
      )}

      {fleet !== null && (
        <Proposals
          fleet={fleet}
          me={me}
          busy={busy}
          machineName={() => machine.name}
          only={({ fields }) => fields.get("machine") === machine.id || fields.get("place") === place}
          onChange={changed}
        />
      )}
      <Waiting machines={[machine]} one />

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
                    {machine.owner ? "Only you. Share it below." : "Shared with nobody by itself."}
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
                    <td className="actions" hidden={!mayChange(share)}>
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

      {groups.length > 0 && (
        <div className="block">
          <div className="block-head">
            <span className="label">Groups that reach it</span>
            <span className="num faint">{groups.length}</span>
          </div>
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Group</th>
                  <th>People</th>
                  <th>What they may do</th>
                  <th>Through</th>
                </tr>
              </thead>
              <tbody>
                {groups.map(({ id, group, from }) => (
                  <tr key={id}>
                    <td>{group.name}</td>
                    <td className="num">{group.people.size}</td>
                    <td title={group.permissions.list().join(", ")}>{summary(group.permissions.list(), fits)}</td>
                    <td className="muted">{from === null ? "This machine" : fleet?.fleets.get(from)?.name}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <span className="field-hint">Change them under Fleets.</span>
        </div>
      )}

      {fleet !== null && may(machine, "access.see") && (
        <OwnPermissions fleet={fleet} place={place} name={machine.name} me={me} busy={busy} onChange={changed} />
      )}

      <form ref={formRef} className="block" hidden={!sharing} onSubmit={(e) => void submitShare(e)}>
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
          <HowLong term={term} onChange={setTerm} />
        </div>
        <div className="form-row tight">
          <StartLater term={term} onChange={setTerm} />
          <label className="check">
            <input type="checkbox" checked={once} onChange={(e) => setOnce(e.target.checked)} />
            One visit only
          </label>
        </div>
        <PermissionPicker value={permissions} onChange={setPermissions} fits={fits} most={most} />
        {fleet !== null && <TakesAnother fleet={fleet} me={me} when={another} />}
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
          browser signs each share into the fleet's list of changes, and the machine checks the signature itself.
        </p>
      </form>
    </div>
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

      <div className="block" hidden={machine.fleet !== null && !may(machine, "machines.remove")}>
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
  // Where it can go, and what they choose.
  const [places, setPlaces] = useState<{ id: string; path: string }[]>([]);
  const [into, setInto] = useState("");

  // The list has the last word on it, not the relay.
  const { id, fleet, publicKey } = machine;
  useEffect(() => {
    void (async () => {
      const listed = fleet === null ? null : (await readList(identity, fleet)).fleet.machines.get(id)?.key;
      const key = listed === undefined ? null : (listed ?? publicKey);
      setPrint(key === null ? "not in the list" : await fingerprint(fromBase64(key)));
    })().catch((caught: unknown) => setError(errorMessage(caught)));
  }, [identity, id, fleet, publicKey]);

  // The browser that made the code knows where it goes: anywhere else, they
  // say so.
  const askWhere = fleet === null && check === "unknown" ? machine.enrollFleet : null;
  useEffect(() => {
    if (askWhere === null) return;
    void readList(identity, askWhere).then(
      ({ fleet }) => {
        const allowed = (id: string): boolean =>
          fleet.permissions(toBase64(identity.publicKey), `fleet:${id}`, unixSeconds()).has("machines.add");
        const all = treeOf(fleet).filter((node) => allowed(node.id));
        setPlaces(all.map(({ id }) => ({ id, path: pathOf(fleet, id) })));
        setInto(all[0]?.id ?? "");
      },
      (caught: unknown) => setError(errorMessage(caught)),
    );
  }, [identity, askWhere]);

  if (publicKey === null) return null;

  const confirm = async (): Promise<void> => {
    setBusy(true);
    setError(null);
    try {
      if (check !== "confirm") {
        if (machine.enrollFleet === null || into === "") throw new Error("you may not add machines to that fleet any more");
        await addMachine(identity, machine, { fleet: machine.enrollFleet, into });
      }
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
            This key was signed into the fleet's list by who added it; every view is checked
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
              It's the machine that used your enrollment code. Adding it to the fleet takes a fresh second factor;
              until then nobody has access, you included.
            </p>
          ) : (
            <p className="prose" style={{ fontSize: 12 }}>
              It isn't in a fleet yet, so nobody has access. The browser or app that made its enrollment code adds
              it. From here, first compare this fingerprint with the machine's own: on Windows, the line "machine key
              fingerprint" in <code>C:\ProgramData\HawkAgent\hawk-agent.log</code>; on Linux,{" "}
              <code>sudo hawk-agent fingerprint</code>.
            </p>
          )}
          {places.length > 1 && (
            <label className="field" style={{ maxWidth: 320 }}>
              <span className="label faint">Into</span>
              <select className="select" value={into} onChange={(e) => setInto(e.target.value)}>
                {places.map(({ id, path }) => (
                  <option key={id} value={id}>
                    {path}
                  </option>
                ))}
              </select>
            </label>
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
