// Fleets inside fleets, with the machines, groups and people of each; a
// group's own page; and what someone may do somewhere, and why.
//
// All of it is read from a top fleet's list of changes (security/fleet.ts) and
// changed by adding to that, signed here: what the list wouldn't take isn't
// offered, or is refused before it's sent.
import { type FormEvent, type JSX, useCallback, useEffect, useMemo, useRef, useState } from "react";

import { type EnrollmentCode, describeLimits, fleets as listFleets } from "../api.js";
import {
  type Node,
  counted,
  coversText,
  keptOutOf,
  listed,
  machinesIn,
  machinesOf,
  mostAt,
  pathOf,
  peopleAt,
  reaching,
  reasons,
  said,
  treeOf,
} from "../groups.js";
import { SETS, summary } from "../permissions.js";
import { offerOf } from "../proposals.js";
import type { Machine } from "../protocol.js";
import { toBase64 } from "../security/crypto.js";
import { createEnrollment } from "../security/e2e.js";
import { type Fleet, type Group, type Member, Permissions, type Place } from "../security/fleet.js";
import type { Identity } from "../security/keys.js";
import { type Made, change, newId, ownList, readList, unixSeconds } from "../security/lists.js";
import { Alert, ConfirmButton, Dot, Tag, errorMessage } from "../ui.js";
import { Enrollment } from "./Machines.js";
import { statusText, statusTone } from "./machineText.js";
import {
  FOR_GOOD,
  HowLong,
  KeyChanged,
  KeyChangedError,
  RecipientKey,
  StartLater,
  asItIs,
  limitsOf,
  recipient,
} from "./People.js";
import { FleetSettings } from "./FleetSettings.js";
import { HandOver, Offered } from "./HandOver.js";
import { OwnPermissions } from "./OwnPermissions.js";
import { PermissionPicker } from "./PermissionPicker.js";
import { Proposals, ProposedNote, SecondPersonRule, TakesAnother } from "./Proposals.js";
import { SetupFiles } from "./SetupFiles.js";
import { Waiting } from "./Waiting.js";

const ALL_FIT = (): boolean => true;

// What's open: a fleet, a group, or a new group that covers a fleet at first.
type Open = { top: string; kind: "fleet" | "group" | "new"; id: string };

// What it takes for a fleet to be of any use to someone here.
const USES = ["access.see", "machines.add", "machines.move", "fleets.create", "fleets.remove", "config.change"];

// Makes a change, or proposes it; null if it didn't go through.
type Change = (kind: string, fields: [string, string][]) => Promise<Made | null>;

interface Shown {
  fleet: Fleet;
  me: string;
  machines: ReadonlyMap<string, Machine>;
  busy: boolean;
  onChange: Change;
  onOpen: (kind: Open["kind"], id: string) => void;
}

// To make changes that are more than one.
interface Signing {
  identity: Identity;
  onChanged: () => Promise<void>;
}

const holds = ({ fleet, me }: Pick<Shown, "fleet" | "me">, place: Place, permission: string): boolean =>
  fleet.permissions(me, place, unixSeconds()).has(permission);

// Whether one person isn't enough for this change.
const takesAnother = ({ fleet, me }: Pick<Shown, "fleet" | "me">, kind: string, fields: [string, string][]): boolean =>
  fleet.allows(me, kind, fields, unixSeconds()) === "with another";

const machineName = (machines: Shown["machines"], id: string): string => machines.get(id)?.name ?? `Machine ${id.slice(0, 8)}`;

export function FleetsPage({
  machines: all,
  identity,
  visible,
}: {
  machines: Machine[];
  identity: Identity;
  visible: boolean;
}): JSX.Element {
  const me = toBase64(identity.publicKey);
  const [fleets, setFleets] = useState<Fleet[] | null>(null);
  const [open, setOpen] = useState<Open | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [proposed, setProposed] = useState(false);
  const [enrollment, setEnrollment] = useState<{ code: EnrollmentCode; into: string } | null>(null);
  const machines = useMemo(() => new Map(all.map((machine) => [machine.id, machine])), [all]);

  const refresh = useCallback(async (): Promise<void> => {
    try {
      const entries = await listFleets();
      // One that can't be read doesn't hide the others.
      const read = await Promise.allSettled(entries.map(({ id }) => readList(identity, id)));
      setFleets(read.flatMap((one) => (one.status === "fulfilled" ? [one.value.fleet] : [])));
      const failed = read.find((one) => one.status === "rejected");
      if (failed !== undefined) setError(errorMessage(failed.reason));
    } catch (caught) {
      setError(errorMessage(caught));
      setFleets((before) => before ?? []);
    }
  }, [identity]);

  // Lists change here, on other devices, and when a new machine is put in one.
  const placed = all.map(({ id, fleet }) => `${id} ${fleet}`).join();
  useEffect(() => {
    if (!visible) return;
    void refresh();
    const timer = window.setInterval(() => void refresh(), 30_000);
    return () => window.clearInterval(timer);
  }, [visible, refresh, placed]);

  const run = async (action: () => Promise<unknown>): Promise<boolean> => {
    setError(null);
    setProposed(false);
    setBusy(true);
    try {
      await action();
      await refresh();
      return true;
    } catch (caught) {
      setError(errorMessage(caught));
      return false;
    } finally {
      setBusy(false);
    }
  };

  // This account's own first, and of each only what they've any use for.
  const shown = (fleets ?? [])
    .map((fleet) => ({
      fleet,
      nodes: treeOf(fleet).filter(({ id }) => USES.some((permission) => holds({ fleet, me }, `fleet:${id}`, permission))),
    }))
    .filter(({ nodes }) => nodes.length > 0)
    .sort((a, b) => Number(b.fleet.owner === me) - Number(a.fleet.owner === me));

  const current = ((): { fleet: Fleet; kind: Open["kind"]; id: string } | null => {
    const found = shown.find(({ fleet }) => fleet.id === open?.top);
    if (open !== null && found !== undefined) {
      const there = open.kind === "group" ? found.fleet.groups.has(open.id) : found.fleet.has(`fleet:${open.id}`);
      if (there) return { fleet: found.fleet, kind: open.kind, id: open.id };
    }
    const first = found ?? shown[0];
    return first === undefined ? null : { fleet: first.fleet, kind: "fleet", id: first.nodes[0]!.id };
  })();

  const select = (next: Open): void => {
    setError(null);
    if (next.id !== current?.id) setProposed(false);
    setOpen(next);
  };

  const make = (fleet: Fleet): Change => async (kind, fields) => {
    let made: Made | null = null;
    await run(async () => {
      made = await change(identity, fleet.id, kind, fields);
      setProposed(made === "proposed");
    });
    return made;
  };
  const offered = (fleets ?? []).filter((fleet) => offerOf(fleet, unixSeconds())?.to === me);

  const pane = ((): JSX.Element | null => {
    if (current === null) return null;
    const { fleet, kind, id } = current;
    const props: Shown = {
      fleet,
      me,
      machines,
      busy,
      onChange: make(fleet),
      onOpen: (kind, id) => select({ top: fleet.id, kind, id }),
    };
    if (kind === "fleet") {
      const enroll = (): Promise<boolean> =>
        run(async () => {
          const code = await createEnrollment(identity, { fleet: fleet.id, into: id });
          setEnrollment({ code, into: fleet.fleets.get(id)?.name ?? "" });
        });
      return <FleetPane key={id} {...props} id={id} identity={identity} onChanged={refresh} onEnroll={() => void enroll()} />;
    }
    return kind === "group" ? (
      <GroupPane key={id} {...props} id={id} covers={[]} />
    ) : (
      <GroupPane key={`new in ${id}`} {...props} id={null} covers={[`fleet:${id}`]} />
    );
  })();

  return (
    <div className="console">
      <aside className="rail" aria-label="Fleets">
        <div className="rail-head">
          <span className="label">Fleets</span>
        </div>
        <div className="rail-list">
          {shown.map(({ fleet, nodes }) => (
            <TopFleet
              key={fleet.id}
              fleet={fleet}
              nodes={nodes}
              me={me}
              open={current?.fleet === fleet ? current : null}
              onOpen={(kind, id) => select({ top: fleet.id, kind, id })}
            />
          ))}
        </div>
        <div className="rail-foot">A group reaches what it covers, with all that's inside.</div>
      </aside>
      <section className="pane" aria-label="Fleet">
        {error !== null && (
          <div style={{ padding: "14px 14px 0" }}>
            <Alert>{error}</Alert>
          </div>
        )}
        {proposed && (
          <div style={{ padding: "14px 14px 0" }}>
            <ProposedNote where="here" />
          </div>
        )}
        {enrollment !== null && (
          <Enrollment enrollment={enrollment.code} into={enrollment.into} onDone={() => setEnrollment(null)} />
        )}
        {offered.map((fleet) => (
          <Offered
            key={fleet.id}
            fleet={fleet}
            busy={busy}
            onChange={async (kind, fields) => {
              const made = await make(fleet)(kind, fields);
              if (made !== null && kind === "take-over") select({ top: fleet.id, kind: "fleet", id: fleet.id });
              return made;
            }}
          />
        ))}
        {fleets === null && error === null && (
          <div className="empty" aria-busy>
            Reading the lists…
          </div>
        )}
        {fleets !== null && pane === null && (
          <div className="empty">
            <h2>No fleet yet</h2>
            <p>
              A fleet holds machines, and other fleets. Groups say who may do what in it: a team for every machine, or
              for one office's.
            </p>
            <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void run(() => ownList(identity))}>
              Start a fleet
            </button>
          </div>
        )}
        {pane}
      </section>
    </div>
  );
}

function TopFleet({
  fleet,
  nodes,
  me,
  open,
  onOpen,
}: {
  fleet: Fleet;
  nodes: Node[];
  me: string;
  open: { kind: Open["kind"]; id: string } | null;
  onOpen: Shown["onOpen"];
}): JSX.Element {
  // Those that reach something whose access they may see.
  const seen = nodes.filter(({ id }) => holds({ fleet, me }, `fleet:${id}`, "access.see"));
  const groups = new Map(seen.flatMap(({ id }) => reaching(fleet, `fleet:${id}`)).map(({ id, group }) => [id, group]));
  // One that covers single machines isn't any fleet's.
  for (const [id, group] of fleet.groups) {
    if (group.name !== null && [...group.covers].some((place) => holds({ fleet, me }, place, "access.see"))) groups.set(id, group);
  }
  const top = Math.min(...nodes.map(({ depth }) => depth));
  return (
    <div className="fleet-top">
      {fleet.owner !== me && <div className="fleet-of label faint truncate">{fleet.ownerAddress}</div>}
      {nodes.map((node) => (
        <button
          key={node.id}
          type="button"
          className="fleet-item"
          style={{ paddingLeft: 12 + (node.depth - top) * 16 }}
          aria-current={open?.kind !== "group" && open?.id === node.id}
          onClick={() => onOpen("fleet", node.id)}
        >
          <span className="truncate">{node.name}</span>
          <span className="num faint" title={counted(node.all, "machine")}>
            {node.all}
          </span>
        </button>
      ))}
      {groups.size > 0 && <div className="fleet-of label faint">Groups</div>}
      {[...groups]
        .sort(([, a], [, b]) => (a.name ?? "").localeCompare(b.name ?? ""))
        .map(([id, group]) => (
          <button
            key={id}
            type="button"
            className="fleet-item"
            aria-current={open?.kind === "group" && open.id === id}
            onClick={() => onOpen("group", id)}
          >
            <span className="truncate">{group.name}</span>
            <span className="num faint" title={counted(group.people.size, "person", "people")}>
              {group.people.size}
            </span>
          </button>
        ))}
    </div>
  );
}

// --- A fleet ----------------------------------------------------------------------

function FleetPane({
  id,
  identity,
  onChanged,
  onEnroll,
  ...shown
}: Shown & Signing & { id: string; onEnroll: () => void }): JSX.Element {
  const { fleet, me, machines, busy, onChange, onOpen } = shown;
  const place: Place = `fleet:${id}`;
  const { name, parent } = fleet.fleets.get(id) ?? { name: "", parent: null };
  const [naming, setNaming] = useState<{ what: "rename" | "inside"; name: string } | null>(null);
  const [asking, setAsking] = useState<string>("");

  const may = (permission: string): boolean => holds(shown, place, permission);
  const node = treeOf(fleet).find((node) => node.id === id);
  const here = [...fleet.machines].filter(([, machine]) => machine.fleet === id).map(([id]) => id);
  here.sort((a, b) => machineName(machines, a).localeCompare(machineName(machines, b)));
  const inside = [...fleet.fleets.values()].filter((inner) => inner.parent === id).length;
  const groups = reaching(fleet, place);
  const people = peopleAt(fleet, place, unixSeconds());
  const mayMove = may("machines.move");
  const targets = treeOf(fleet).filter((node) => node.id !== id && holds(shown, `fleet:${node.id}`, "machines.move"));

  const submitName = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    if (naming === null) return;
    const wanted = naming.name.trim();
    const inner = newId();
    const done =
      naming.what === "rename"
        ? await onChange("rename-fleet", [["id", id], ["name", wanted]])
        : await onChange("add-fleet", [["id", inner], ["name", wanted], ["parent", id]]);
    if (done) setNaming(null);
  };

  return (
    <>
      <div className="pane-head">
        <div className="pane-title">
          <h1>
            <span className="truncate">{name}</span>
          </h1>
          <span className="sub truncate">
            {parent !== null && `${pathOf(fleet, parent)} · `}
            {counted(node?.all ?? 0, "machine")}
          </span>
        </div>
        <div className="pane-actions">
          {holds(shown, `fleet:${parent ?? id}`, "fleets.create") && (
            <button type="button" className="btn" onClick={() => setNaming({ what: "rename", name })}>
              Rename
            </button>
          )}
          {may("fleets.create") && (
            <button type="button" className="btn" onClick={() => setNaming({ what: "inside", name: "" })}>
              New fleet inside
            </button>
          )}
          {parent !== null && inside === 0 && here.length === 0 && may("fleets.remove") && (
            <ConfirmButton
              disabled={busy}
              confirmLabel={`Remove ${name}?`}
              onConfirm={() => void onChange("remove-fleet", [["id", id]]).then((done) => done && onOpen("fleet", parent))}
            >
              Remove
            </ConfirmButton>
          )}
          {may("machines.add") && (
            <button type="button" className="btn btn-accent" disabled={busy} onClick={onEnroll}>
              Add a machine
            </button>
          )}
        </div>
      </div>
      <div className="pane-body">
        {naming !== null && (
          <form className="block" onSubmit={(event) => void submitName(event)}>
            <span className="label">{naming.what === "rename" ? `Rename ${name}` : `A new fleet in ${name}`}</span>
            <div className="form-row">
              <label className="field">
                <span className="label faint">Name</span>
                <input
                  className="input"
                  autoFocus
                  required
                  maxLength={60}
                  placeholder="Paris"
                  value={naming.name}
                  onChange={(event) => setNaming({ ...naming, name: event.target.value })}
                />
              </label>
              <button type="submit" className="btn btn-primary" disabled={busy || naming.name.trim() === ""}>
                {naming.what === "rename" ? "Rename" : "Create"}
              </button>
              <button type="button" className="btn btn-ghost" onClick={() => setNaming(null)}>
                Cancel
              </button>
            </div>
          </form>
        )}

        <Proposals fleet={fleet} me={me} busy={busy} machineName={(id) => machineName(machines, id)} onChange={onChange} />
        <Waiting machines={machinesIn(fleet, id).flatMap((id) => machines.get(id) ?? [])} />

        <div className="block">
          <div className="block-head">
            <span className="label">Machines</span>
            <span className="num faint">{here.length}</span>
          </div>
          <div className="table-wrap">
            <table className="table">
              <tbody>
                {here.length === 0 && (
                  <tr>
                    <td className="muted">{inside > 0 ? "None of its own; the fleets inside have theirs." : "None yet."}</td>
                  </tr>
                )}
                {here.map((id) => {
                  const machine = machines.get(id);
                  return (
                    <tr key={id}>
                      <td>
                        <span className="cell">
                          {machine !== undefined && <Dot tone={statusTone(machine)} title={statusText(machine)} />}
                          <span className="truncate">{machineName(machines, id)}</span>
                        </span>
                      </td>
                      <td className="actions">
                        {mayMove && targets.length > 0 && (
                          <select
                            className="select fleet-move"
                            aria-label={`Move ${machineName(machines, id)} to another fleet`}
                            value=""
                            disabled={busy}
                            onChange={(event) => void onChange("move-machine", [["id", id], ["into", event.target.value]])}
                          >
                            <option value="">Move to…</option>
                            {targets.map(({ id }) => (
                              <option key={id} value={id}>
                                {pathOf(fleet, id)}
                              </option>
                            ))}
                          </select>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </div>

        {may("machines.add") && (
          <SetupFiles fleet={fleet} id={id} identity={identity} me={me} busy={busy} onChanged={onChanged} />
        )}

        {may("access.see") && (
          <>
            <div className="block">
              <div className="block-head">
                <span className="label">Groups</span>
                <span className="num faint">{groups.length}</span>
                {may("access.groups") && (
                  <button type="button" className="btn btn-sm" style={{ marginLeft: "auto" }} onClick={() => onOpen("new", id)}>
                    New group
                  </button>
                )}
              </div>
              <div className="table-wrap">
                <table className="table">
                  <tbody>
                    {groups.length === 0 && (
                      <tr>
                        <td className="muted">None. A group lets people in, all with the same permissions.</td>
                      </tr>
                    )}
                    {groups.map(({ id, group, from }) => (
                      <tr key={id}>
                        <td>
                          <span className="cell">
                            <button type="button" className="link truncate" onClick={() => onOpen("group", id)}>
                              {group.name}
                            </button>
                            {from !== null && <Tag>From {fleet.fleets.get(from)?.name}</Tag>}
                          </span>
                        </td>
                        <td className="muted">{summary(group.permissions.list())}</td>
                        <td className="num muted">{counted(group.people.size, "person", "people")}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>

            <OwnPermissions fleet={fleet} place={place} name={name} me={me} busy={busy} onChange={onChange} />

            <div className="block">
              <div className="block-head">
                <span className="label">People</span>
                <span className="num faint">{people.length}</span>
              </div>
              <div className="table-wrap">
                <table className="table">
                  <tbody>
                    {people.map(({ key, address, through }) => (
                      <tr key={key}>
                        <td>
                          <span className="cell">
                            <span className="truncate">{address}</span>
                            {key === me && <Tag>You</Tag>}
                          </span>
                        </td>
                        <td className="muted">{through.join(", ")}</td>
                        <td className="actions">
                          <button type="button" className="btn btn-sm" onClick={() => setAsking(asking === key ? "" : key)}>
                            {key === me ? "What can you do here?" : "What can they do here?"}
                          </button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
            {asking !== "" && <WhatCan key={asking} {...shown} person={asking} fleetId={id} onClose={() => setAsking("")} />}
          </>
        )}

        <FleetSettings
          fleet={fleet}
          id={id}
          mayChange={may("config.change")}
          mayLoosen={may("config.loosen")}
          me={me}
          busy={busy}
          onSave={(settings) => onChange("settings", [["id", id], ["settings", settings]])}
        />
        {parent === null && <SecondPersonRule fleet={fleet} me={me} mayChange={may("*")} busy={busy} onChange={onChange} />}
        {parent === null && <HandOver fleet={fleet} me={me} busy={busy} onChange={onChange} />}
      </div>
    </>
  );
}

// "What can Ana do here?", on the fleet or on one machine in it.
function WhatCan({
  fleet,
  me,
  machines,
  person,
  fleetId,
  onClose,
}: Shown & { person: string; fleetId: string; onClose: () => void }): JSX.Element {
  const [place, setPlace] = useState<Place>(`fleet:${fleetId}`);
  // It opens below everyone, which can be off the screen.
  const block = useRef<HTMLDivElement>(null);
  useEffect(() => {
    block.current?.scrollIntoView({ block: "nearest" });
  }, []);
  const now = unixSeconds();
  const at = fleet.has(place) ? place : (`fleet:${fleetId}` as const);
  const address =
    person === fleet.owner
      ? fleet.ownerAddress
      : ([...fleet.groups.values()].map(({ people }) => people.get(person)?.address).find((one) => one !== undefined) ?? "");
  const all = reasons(fleet, person, at, now);
  const inside = machinesIn(fleet, fleetId)
    .map((id) => ({ id, name: machineName(machines, id) }))
    .sort((a, b) => a.name.localeCompare(b.name));
  return (
    <div className="block" role="region" aria-label={`What ${address} can do`} ref={block}>
      <div className="block-head">
        <span className="label">What can {person === me ? "you" : address} do here?</span>
        <button type="button" className="btn btn-sm btn-ghost" style={{ marginLeft: "auto" }} onClick={onClose}>
          Close
        </button>
      </div>
      <label className="field" style={{ maxWidth: 360 }}>
        <span className="label faint">On</span>
        <select className="select" value={at} onChange={(event) => setPlace(event.target.value as Place)}>
          <option value={`fleet:${fleetId}`}>All of {fleet.fleets.get(fleetId)?.name}</option>
          {inside.map(({ id, name }) => (
            <option key={id} value={`machine:${id}`}>
              {name}
            </option>
          ))}
        </select>
      </label>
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
                  Nothing.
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
      <span className="field-hint">What a machine doesn't have, or its config leaves out, nobody can do there.</span>
    </div>
  );
}

// --- A group ----------------------------------------------------------------------

function GroupPane({ id, covers: first, ...shown }: Shown & { id: string | null; covers: Place[] }): JSX.Element {
  const { fleet, me, machines, busy, onChange, onOpen } = shown;
  const group = id === null ? undefined : fleet.groups.get(id);
  const [name, setName] = useState(group?.name ?? "");
  const [permissions, setPermissions] = useState<string[]>(group?.permissions.list() ?? SETS[0]!.permissions);
  const [covers, setCovers] = useState<Place[]>(group === undefined ? first : [...group.covers]);
  const now = unixSeconds();

  // One it covered may be gone since.
  const chosen = new Set(covers.filter((place) => fleet.has(place)));
  const given = { permissions: new Permissions(new Set(permissions)), covers: chosen };
  const same = (one: Iterable<string>, other: Iterable<string>): boolean =>
    [...one].sort().join(",") === [...other].sort().join(",");
  const changed =
    group === undefined ||
    name.trim() !== group.name ||
    !same(permissions, group.permissions.list()) ||
    !same(chosen, group.covers);
  const mayChange = group === undefined || fleet.gives(me, "access.groups", id, [group], now, null);
  const allowed = fleet.gives(me, "access.groups", id, [group, given], now, null);
  const reached = machinesOf(fleet, id, chosen).length;
  const shut = keptOutOf(fleet, id, chosen).map((place) => {
    const at = place.slice(place.indexOf(":") + 1);
    return place.startsWith("fleet:") ? (fleet.fleets.get(at)?.name ?? "") : machineName(machines, at);
  });
  const count = group?.people.size ?? 0;
  const who = count === 0 ? "whoever is put in it" : counted(count, "person", "people");

  const fields = (to: string): [string, string][] => [
    ["id", to],
    ["name", name.trim()],
    ["permissions", permissions.join(",")],
    ["covers", [...chosen].join(",")],
  ];

  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    const to = id ?? newId();
    const made = await onChange("group", fields(to));
    if (made === "made") onOpen("group", to);
    else if (made === "proposed" && group !== undefined) {
      // It is still what it was.
      setName(group.name ?? "");
      setPermissions(group.permissions.list());
      setCovers([...group.covers]);
    }
  };

  return (
    <>
      <div className="pane-head">
        <div className="pane-title">
          <h1>
            <span className="truncate">{group?.name ?? "New group"}</span>
          </h1>
          <span className="sub truncate">
            {group === undefined
              ? "People in it all have the same permissions"
              : `${summary(group.permissions.list())} on ${coversText(fleet, group.covers, (id) => machines.get(id)?.name ?? null)}`}
          </span>
        </div>
        {group !== undefined && id !== null && mayChange && (
          <div className="pane-actions">
            <ConfirmButton
              disabled={busy}
              confirmLabel={count === 0 ? "Remove it?" : `Take it from ${who}?`}
              onConfirm={() => void onChange("remove-group", [["id", id]])}
            >
              Remove
            </ConfirmButton>
          </div>
        )}
      </div>
      <div className="pane-body">
        {group !== undefined && id !== null && <GroupPeople {...shown} id={id} group={group} />}

        <form className="block" onSubmit={(event) => void submit(event)}>
          <span className="label">{group === undefined ? "The group" : "What it is"}</span>
          {!mayChange && (
            <span className="field-hint">
              You can't change it: that takes “Change groups”, and all that it may do, everywhere it reaches.
            </span>
          )}
          <fieldset className="group-form" disabled={!mayChange}>
            <label className="field" style={{ maxWidth: 420 }}>
              <span className="label faint">Name</span>
              <input
                className="input"
                required
                maxLength={60}
                placeholder="Technicians"
                value={name}
                onChange={(event) => setName(event.target.value)}
              />
            </label>
            <div className="field">
              <span className="label faint">Covers</span>
              <Covers {...shown} id={id} value={chosen} onPick={setCovers} />
              {shut.length > 0 && (
                <span className="field-hint">
                  It doesn't reach {shut.length > 3 ? `${shut.length} places` : listed(shut.sort((a, b) => a.localeCompare(b)))} in there, with
                  only permissions of {shut.length === 1 ? "its" : "their"} own.
                </span>
              )}
            </div>
            <PermissionPicker
              value={permissions}
              onChange={setPermissions}
              fits={ALL_FIT}
              most={fleet.owner === me || !mayChange ? undefined : mostAt(fleet, me, chosen, now)}
              wide={[...chosen].some((place) => place.startsWith("fleet:"))}
            />
            {permissions.length > 0 && chosen.size > 0 && changed && (
              <p className="prose signs">{said(who, given.permissions, reached)}</p>
            )}
            <TakesAnother fleet={fleet} me={me} when={id !== null && changed && takesAnother(shown, "group", fields(id))} />
            {mayChange && !allowed && chosen.size > 0 && (
              <span className="warn">You can't give more than you have yourself, or anywhere you may not change groups.</span>
            )}
            <div className="form-row tight" hidden={!mayChange}>
              <button
                type="submit"
                className="btn btn-primary"
                disabled={busy || !changed || !allowed || name.trim() === "" || permissions.length === 0 || chosen.size === 0}
              >
                {busy ? "Signing…" : group === undefined ? "Create the group" : "Save"}
              </button>
              {group === undefined && first[0] !== undefined && (
                <button type="button" className="btn btn-ghost" onClick={() => onOpen("fleet", first[0]!.slice("fleet:".length))}>
                  Cancel
                </button>
              )}
            </div>
          </fieldset>
        </form>
      </div>
    </>
  );
}

// How many single machines are listed before there's something to find them by.
const MACHINES_SHOWN = 50;

// Fleets, each with all that's in it, and single machines.
function Covers({
  fleet,
  me,
  machines,
  id: group,
  value,
  onPick,
}: Shown & { id: string | null; value: ReadonlySet<Place>; onPick: (next: Place[]) => void }): JSX.Element {
  const [text, setText] = useState("");
  const toggle = (place: Place, on: boolean): void =>
    onPick(on ? [...value, place] : [...value].filter((other) => other !== place));
  // In a fleet above that's ticked: it goes with that.
  const within = (place: Place): boolean => !value.has(place) && fleet.reaches(group, value, place);
  const allowed = (place: Place): boolean => value.has(place) || holds({ fleet, me }, place, "access.groups");
  const row = (place: Place, name: string, depth: number, hint: string): JSX.Element => (
    <label key={place} className={allowed(place) ? "check" : "check off"} style={{ paddingLeft: depth * 18 }}>
      <input
        type="checkbox"
        checked={value.has(place) || within(place)}
        disabled={within(place) || !allowed(place)}
        onChange={(event) => toggle(place, event.target.checked)}
      />
      <span className="truncate">{name}</span>
      <span className="faint">{hint}</span>
    </label>
  );
  const wanted = text.trim().toLowerCase();
  const single = [...fleet.machines]
    .map(([id, machine]) => ({ id, name: machineName(machines, id), path: pathOf(fleet, machine.fleet) }))
    .filter(({ id, name }) => value.has(`machine:${id}`) || (allowed(`machine:${id}`) && name.toLowerCase().includes(wanted)))
    .sort((a, b) => Number(value.has(`machine:${b.id}`)) - Number(value.has(`machine:${a.id}`)) || a.name.localeCompare(b.name));
  return (
    <div className="covers">
      <div className="scripts-machines">
        {treeOf(fleet).map(({ id, name, depth, all }) => row(`fleet:${id}`, name, depth, counted(all, "machine")))}
      </div>
      {fleet.machines.size > 0 && (
        <details open={single.some(({ id }) => value.has(`machine:${id}`))}>
          <summary>Single machines</summary>
          <input
            className="input"
            type="search"
            aria-label="Find a machine"
            placeholder="Find a machine"
            value={text}
            onChange={(event) => setText(event.target.value)}
          />
          <div className="scripts-machines">
            {single.slice(0, MACHINES_SHOWN).map(({ id, name, path }) => row(`machine:${id}`, name, 0, path))}
            {single.length > MACHINES_SHOWN && <span className="faint">{single.length - MACHINES_SHOWN} more: type a name.</span>}
          </div>
        </details>
      )}
    </div>
  );
}

function GroupPeople({ fleet, me, machines, busy, onChange, id, group }: Shown & { id: string; group: Group }): JSX.Element {
  const [email, setEmail] = useState("");
  const [editing, setEditing] = useState<{ key: string; member: Member } | null>(null);
  const [term, setTerm] = useState(FOR_GOOD);
  const [problem, setProblem] = useState<string | null>(null);
  const [keyChange, setKeyChange] = useState<KeyChangedError["change"] | null>(null);
  const now = unixSeconds();
  const may = fleet.gives(me, "access.people", id, [group], now, now);
  const people = [...group.people].sort(([, a], [, b]) => a.address.localeCompare(b.address));
  const reached = machinesOf(fleet, id, group.covers).length;

  const reset = (): void => {
    setEditing(null);
    setEmail("");
    setTerm(FOR_GOOD);
  };

  const time = (at: number | null): string => (at === null ? "-" : String(at));
  // Whose key it is doesn't matter yet: the owner is in no group.
  const another = ((): boolean => {
    try {
      const { from, until } = limitsOf(term, now);
      return takesAnother({ fleet, me }, "put", [
        ["group", id],
        ["person", editing?.key ?? fleet.owner],
        ["address", email.trim() || "-"],
        ["from", time(from)],
        ["until", time(until)],
      ]);
    } catch {
      return false;
    }
  })();

  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setProblem(null);
    try {
      const { from, until } = limitsOf(term, unixSeconds());
      if (!fleet.gives(me, "access.people", id, [group], unixSeconds(), until)) {
        throw new Error("they can't be in it for longer than you have all this yourself");
      }
      const { person, address } =
        editing === null ? await recipient(email) : { person: editing.key, address: editing.member.address };
      if (person === fleet.owner) throw new Error("that's the fleet's owner, who may do everything already");
      const done = await onChange("put", [
        ["group", id],
        ["person", person],
        ["address", address],
        ["from", time(from)],
        ["until", time(until)],
      ]);
      if (done) reset();
    } catch (caught) {
      if (caught instanceof KeyChangedError) setKeyChange(caught.change);
      setProblem(errorMessage(caught));
    }
  };

  return (
    <div className="block">
      <Proposals
        fleet={fleet}
        me={me}
        busy={busy}
        machineName={(id) => machineName(machines, id)}
        only={({ fields }) => fields.get("group") === id || fields.get("id") === id}
        onChange={onChange}
      />
      <div className="block-head">
        <span className="label">People</span>
        <span className="num faint">{people.length}</span>
      </div>
      <div className="table-wrap">
        <table className="table">
          <tbody>
            {people.length === 0 && (
              <tr>
                <td className="muted">Nobody yet.</td>
              </tr>
            )}
            {people.map(([key, member]) => (
              <tr key={key}>
                <td>
                  <span className="cell">
                    <span className="truncate">{member.address}</span>
                    {key === me && <Tag>You</Tag>}
                    {member.from !== null && member.from > now && <Tag tone="idle">Scheduled</Tag>}
                    {member.until !== null && member.until <= now && <Tag tone="idle">Over</Tag>}
                  </span>
                </td>
                <td>
                  <RecipientKey email={member.address} publicKey={key} />
                </td>
                <td className="num muted">{describeLimits({ ...member, once: false }) || "until taken out"}</td>
                <td className="actions">
                  {may && (
                    <>
                      <button
                        type="button"
                        className="btn btn-sm"
                        disabled={busy}
                        onClick={() => {
                          setEditing({ key, member });
                          setEmail(member.address);
                          setTerm(asItIs(member));
                        }}
                      >
                        Change
                      </button>
                      <ConfirmButton
                        small
                        disabled={busy}
                        confirmLabel="Confirm"
                        onConfirm={() => void onChange("take", [["group", id], ["person", key]])}
                      >
                        Take out
                      </ConfirmButton>
                    </>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      {problem !== null && <Alert>{problem}</Alert>}
      {keyChange !== null && (
        <KeyChanged
          change={keyChange}
          onDone={(trusted) => {
            setKeyChange(null);
            if (trusted) setProblem(null);
          }}
        />
      )}
      {may && (
        <form className="block" onSubmit={(event) => void submit(event)}>
          <div className="form-row">
            <label className="field">
              <span className="label faint">{editing === null ? "Put someone in it" : "Change for how long"}</span>
              <input
                className="input"
                type="email"
                placeholder="name@example.com"
                value={email}
                onChange={(event) => setEmail(event.target.value)}
                disabled={editing !== null}
                required
              />
            </label>
            <HowLong term={term} onChange={setTerm} />
          </div>
          <div className="form-row tight">
            <StartLater term={term} onChange={setTerm} />
          </div>
          {email.trim() !== "" && <p className="prose signs">{said(email.trim(), group.permissions, reached)}</p>}
          <TakesAnother fleet={fleet} me={me} when={email.trim() !== "" && another} />
          <div className="form-row tight">
            <button type="submit" className="btn btn-primary" disabled={busy}>
              {busy ? "Signing…" : editing === null ? "Put in the group" : "Save"}
            </button>
            {editing !== null && (
              <button type="button" className="btn btn-ghost" onClick={reset}>
                Cancel
              </button>
            )}
          </div>
        </form>
      )}
    </div>
  );
}
