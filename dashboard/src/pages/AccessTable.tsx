// Who may do what in a fleet: a row for each person, a column for each machine,
// those of the fleets inside too. A cell says it in a word or two, and opens on
// why, and on what this one person may do on that one machine.
import { type JSX, type ReactNode, useEffect, useMemo, useRef, useState } from "react";

import { type Access, accessOf, cellOf, finding, peopleOf } from "../accessTable.js";
import { describeLimits } from "../api.js";
import { machinesIn, reaching, reasons } from "../groups.js";
import { levelOf } from "../permissions.js";
import { type Feature, type Machine, hasFeature } from "../protocol.js";
import { toBase64 } from "../security/crypto.js";
import { type Fleet, Permissions, type Place } from "../security/fleet.js";
import type { Identity } from "../security/keys.js";
import { type Made, unixSeconds, unshare } from "../security/lists.js";
import { Alert, ConfirmButton, Tag, errorMessage } from "../ui.js";
import { RecipientKey } from "./People.js";
import { ShareForm, type Target } from "./ShareForm.js";

// How many of each are shown before a name has to be typed.
const PEOPLE = 50;
const MACHINES = 12;
// With fewer there's nothing to look for.
const MANY = 6;

type Open = { kind: "cell"; person: string; machine: string } | { kind: "person"; person: string } | { kind: "share" };

export function AccessTable({
  fleet,
  id,
  identity,
  machines,
  used,
  onGroup,
  onChanged,
  onMade,
}: {
  fleet: Fleet;
  id: string;
  identity: Identity;
  machines: ReadonlyMap<string, Machine>;
  // The shares for one visit that had it.
  used: readonly string[];
  onGroup: (id: string) => void;
  onChanged: () => Promise<void>;
  onMade: (made: Made) => void;
}): JSX.Element {
  const me = toBase64(identity.publicKey);
  const now = unixSeconds();
  const [text, setText] = useState("");
  const [open, setOpen] = useState<Open | null>(null);
  const mayOn = (machine: string, permission: string): boolean => fleet.permissions(me, `machine:${machine}`, now).has(permission);
  const columns = useMemo(
    () =>
      machinesIn(fleet, id)
        .filter((machine) => mayOn(machine, "access.see"))
        .map((id): Target => ({ id, name: machines.get(id)?.name ?? `Machine ${id.slice(0, 8)}`, machine: machines.get(id) }))
        .sort((a, b) => a.name.localeCompare(b.name)),
    [fleet, id, machines],
  );
  const people = peopleOf(fleet, id, columns.map(({ id }) => id), now, used);
  const shareable = columns.filter(({ id }) => mayOn(id, "access.share"));
  const found = finding(text, people, columns, { person: ({ address }) => address, machine: ({ name }) => name });
  const [rows, shown] = [found.people.slice(0, PEOPLE), found.machines.slice(0, MACHINES)];
  const several = new Set(columns.map(({ id }) => fleet.machines.get(id)?.fleet)).size > 1;
  const more = [
    ...(found.people.length > rows.length ? [`${found.people.length - rows.length} more people`] : []),
    ...(found.machines.length > shown.length ? [`${found.machines.length - shown.length} more machines`] : []),
  ];

  const done = (made: Made): void => {
    setOpen(null);
    onMade(made);
  };
  const addressOf = (key: string): string => people.find((person) => person.key === key)?.address ?? "";

  const dialog = ((): JSX.Element | null => {
    if (open === null) return null;
    const close = (): void => setOpen(null);
    if (open.kind === "share") {
      return (
        <Panel title="Share with someone" onClose={close}>
          <p className="prose muted">
            They need an account on this relay first. For a whole team, or for machines added later too, make a group
            instead.
          </p>
          <ShareForm fleet={fleet} identity={identity} targets={shareable} onChanged={onChanged} onDone={done}>
            <CloseButton onClose={close}>Cancel</CloseButton>
          </ShareForm>
        </Panel>
      );
    }
    const address = addressOf(open.person);
    if (open.kind === "person") {
      return (
        <Panel title={open.person === me ? "What can you do here?" : `What can ${address} do here?`} onClose={close}>
          <WhatCan fleet={fleet} id={id} person={open.person} address={address} machines={columns} />
          <div className="form-row tight">
            <CloseButton onClose={close}>Close</CloseButton>
          </div>
        </Panel>
      );
    }
    const target = columns.find(({ id }) => id === open.machine);
    if (target === undefined) return null;
    return (
      <CellPanel
        key={`${open.person} ${open.machine}`}
        fleet={fleet}
        identity={identity}
        person={open.person}
        address={address}
        target={target}
        access={accessOf(fleet, open.person, target.id, now, used)}
        onGroup={(id) => {
          close();
          onGroup(id);
        }}
        onChanged={onChanged}
        onClose={close}
        onDone={done}
      />
    );
  })();

  return (
    <div className="block" role="region" aria-label="Who may do what">
      <div className="block-head access-head">
        <span className="label">Who may do what</span>
        {people.length + columns.length > MANY && (
          <input
            className="input"
            type="search"
            aria-label="Find a person or a machine"
            placeholder="Find a person or a machine"
            value={text}
            onChange={(event) => setText(event.target.value)}
          />
        )}
        {shareable.length > 0 && (
          <button type="button" className="btn btn-accent" onClick={() => setOpen({ kind: "share" })}>
            Share with someone
          </button>
        )}
      </div>
      {columns.length === 0 ? (
        <p className="prose muted">No machines here yet. Once there are, this says who may do what on each.</p>
      ) : rows.length === 0 ? (
        <p className="prose muted">Nobody and nothing is called that.</p>
      ) : (
        <div className="table-wrap access-wrap">
          <table className="table access-table">
            <thead>
              <tr>
                <th scope="col">Person</th>
                {shown.map(({ id, name }) => (
                  <th key={id} scope="col" title={name}>
                    <span className="truncate">{name}</span>
                    {several && <span className="access-fleet truncate">{fleet.fleets.get(fleet.machines.get(id)?.fleet ?? "")?.name}</span>}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map(({ key, address }) => (
                <tr key={key}>
                  <th scope="row">
                    <span className="cell">
                      <button type="button" className="link truncate" title={address} onClick={() => setOpen({ kind: "person", person: key })}>
                        {address}
                      </button>
                      {key === me && <Tag>You</Tag>}
                    </span>
                  </th>
                  {shown.map(({ id: machine, name, machine: known }) => (
                    <td key={machine}>
                      {key === fleet.owner ? (
                        <span className="access-owner">Owner</span>
                      ) : (
                        <CellButton
                          access={accessOf(fleet, key, machine, now, used)}
                          about={`${address} on ${name}`}
                          fits={(feature) => known === undefined || hasFeature(known, feature)}
                          onOpen={() => setOpen({ kind: "cell", person: key, machine })}
                        />
                      )}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      <span className="field-hint">
        {more.length > 0 && `${more.join(" and ")}: type a name. `}
        Press a cell to change it, or a person for all they may do. What a machine doesn't have, or doesn't allow, nobody
        can do there.
      </span>
      {dialog}
    </div>
  );
}

function CellButton({
  access,
  about,
  fits,
  onOpen,
}: {
  access: Access;
  about: string;
  fits: (feature: Feature) => boolean;
  onOpen: () => void;
}): JSX.Element {
  const { text, note, later } = cellOf(access, fits);
  const label = text === "" ? "nothing" : text.endsWith(" +") ? `${text.slice(0, -2)} and more` : text;
  return (
    <button
      type="button"
      className={text === "" ? "access-cell none" : later ? "access-cell later" : "access-cell"}
      aria-label={`${about}: ${label}${note === "" ? "" : `, ${note}`}`}
      title={note === "" ? undefined : note}
      onClick={onOpen}
    >
      <span>{text === "" ? "–" : text}</span>
      {note !== "" && <span className="access-note truncate">{note}</span>}
    </button>
  );
}

// --- What a cell opens on -----------------------------------------------------------

function Panel({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }): JSX.Element {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => ref.current?.showModal(), []);
  return (
    <dialog
      ref={ref}
      className="dialog"
      aria-label={title}
      onCancel={(event) => {
        // A dialog on top of this one closes by itself.
        if (event.target !== ref.current) return;
        event.preventDefault();
        onClose();
      }}
    >
      <div className="auth-panel access-panel">
        <h1>{title}</h1>
        {children}
      </div>
    </dialog>
  );
}

const CloseButton = ({ onClose, children }: { onClose: () => void; children: ReactNode }): JSX.Element => (
  <button type="button" className="btn btn-ghost" onClick={onClose}>
    {children}
  </button>
);

function CellPanel({
  fleet,
  identity,
  person,
  address,
  target,
  access,
  onGroup,
  onChanged,
  onClose,
  onDone,
}: {
  fleet: Fleet;
  identity: Identity;
  person: string;
  address: string;
  target: Target;
  access: Access;
  onGroup: (id: string) => void;
  onChanged: () => Promise<void>;
  onClose: () => void;
  onDone: (made: Made) => void;
}): JSX.Element {
  const { share, groups } = access;
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const me = toBase64(identity.publicKey);
  const now = unixSeconds();
  const place: Place = `machine:${target.id}`;
  const fits = (feature: Feature): boolean => target.machine === undefined || hasFeature(target.machine, feature);
  const mayChange =
    share === null
      ? fleet.permissions(me, place, now).has("access.share")
      : fleet.gives(me, "access.share", share.id, [fleet.groups.get(share.id)], now, now);
  const already = new Permissions(new Set(groups.flatMap(({ group, when }) => (when === "now" ? group.permissions.list() : []))));
  const from = new Map(reaching(fleet, place).map(({ id, from }) => [id, from]));

  const revoke = async (): Promise<void> => {
    if (share === null) return;
    setBusy(true);
    setError(null);
    try {
      const made = await unshare(identity, fleet, share);
      await onChanged();
      onDone(made);
    } catch (caught) {
      setError(errorMessage(caught));
      setBusy(false);
    }
  };

  return (
    <Panel title={`${address} on ${target.name}`} onClose={onClose}>
      <div className="access-who">
        <span className="label faint">Their key</span>
        <RecipientKey email={address} publicKey={person} />
      </div>
      {groups.length > 0 && (
        <div className="field">
          <span className="label faint">From groups</span>
          {groups.map(({ id, group, member }) => {
            const above = from.get(id);
            const limits = describeLimits({ ...member, once: false });
            return (
              <div key={id} className="access-group">
                <button type="button" className="btn btn-sm" onClick={() => onGroup(id)}>
                  {group.name}
                </button>
                <span>{levelOf(group.permissions.list(), fits) || "Nothing this machine has"}</span>
                <span className="muted">
                  {[typeof above === "string" ? `through ${fleet.fleets.get(above)?.name}` : "", limits].filter(Boolean).join(" · ")}
                </span>
              </div>
            );
          })}
          <span className="field-hint">
            That stays, whatever is chosen below. To change it, open the group.
          </span>
        </div>
      )}
      {error !== null && <Alert>{error}</Alert>}
      {mayChange ? (
        <>
          {groups.length > 0 && <span className="label">{share === null ? "Give them more" : "Given to them alone"}</span>}
          {share?.when === "over" && <p className="prose muted">What they had here alone is over. Save it with another end to give it again.</p>}
          <ShareForm
            fleet={fleet}
            identity={identity}
            targets={[target]}
            before={share ?? undefined}
            person={address}
            already={already}
            onChanged={onChanged}
            onDone={onDone}
          >
            <CloseButton onClose={onClose}>Cancel</CloseButton>
            {share !== null && (
              <span className="access-revoke">
                <ConfirmButton disabled={busy} confirmLabel="Take it away?" onConfirm={() => void revoke()}>
                  Revoke
                </ConfirmButton>
              </span>
            )}
          </ShareForm>
        </>
      ) : (
        <>
          <Reasons fleet={fleet} person={person} place={place} />
          <span className="field-hint">Changing it takes “Share one machine”, and all that they have there.</span>
          <div className="form-row tight">
            <CloseButton onClose={onClose}>Close</CloseButton>
          </div>
        </>
      )}
    </Panel>
  );
}

// --- Everything someone may do -------------------------------------------------------

// On the fleet or on one machine in it, and why.
function WhatCan({
  fleet,
  id,
  person,
  address,
  machines,
}: {
  fleet: Fleet;
  id: string;
  person: string;
  address: string;
  machines: Target[];
}): JSX.Element {
  const [place, setPlace] = useState<Place>(`fleet:${id}`);
  return (
    <>
      {person !== fleet.owner && (
        <div className="access-who">
          <span className="label faint">Their key</span>
          <RecipientKey email={address} publicKey={person} />
        </div>
      )}
      <label className="field" style={{ maxWidth: 360 }}>
        <span className="label faint">On</span>
        <select className="select" value={place} onChange={(event) => setPlace(event.target.value as Place)}>
          <option value={`fleet:${id}`}>All of {fleet.fleets.get(id)?.name}</option>
          {machines.map(({ id, name }) => (
            <option key={id} value={`machine:${id}`}>
              {name}
            </option>
          ))}
        </select>
      </label>
      <Reasons fleet={fleet} person={person} place={place} />
    </>
  );
}

function Reasons({ fleet, person, place }: { fleet: Fleet; person: string; place: Place }): JSX.Element {
  const all = reasons(fleet, person, place, unixSeconds());
  return (
    <div className="table-wrap">
      <table className="table">
        <thead>
          <tr>
            <th>What</th>
            <th>They may</th>
            <th>Because of</th>
          </tr>
        </thead>
        <tbody>
          {all.length === 0 && (
            <tr>
              <td colSpan={3} className="muted">
                {place.startsWith("fleet:") ? "Nothing on all of it. Choose a machine to see what they may do there." : "Nothing."}
              </td>
            </tr>
          )}
          {all.map(({ section, labels, through }) => (
            <tr key={`${section} ${through.join()}`}>
              <td>{section}</td>
              <td className="wrap">{labels.join(", ")}</td>
              <td>{through.join(", ")}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
