// Large changes, which take a second person: those that wait for one, and the
// rule that says which they are.
import { type JSX, useEffect, useRef, useState } from "react";

import { describeLimits, formatShortTime } from "../api.js";
import { addressOf, hoursText, proposalText, proposalsFor, ruleText } from "../proposals.js";
import type { Fleet, Proposal } from "../security/fleet.js";
import { type Made, unixSeconds } from "../security/lists.js";
import { Alert, ConfirmButton } from "../ui.js";

type Change = (kind: string, fields: [string, string][]) => Promise<Made | null>;

export function Proposals({
  fleet,
  me,
  busy,
  machineName,
  only = () => true,
  onChange,
}: {
  fleet: Fleet;
  me: string;
  busy: boolean;
  machineName: (id: string) => string;
  only?: (proposal: Proposal) => boolean;
  onChange: Change;
}): JSX.Element | null {
  const now = unixSeconds();
  const all = proposalsFor(fleet, me, now).filter(([, proposal]) => only(proposal));
  if (all.length === 0) return null;
  return (
    <div className="block" role="region" aria-label="Proposed">
      <div className="block-head">
        <span className="label">Proposed</span>
        <span className="num faint">{all.length}</span>
      </div>
      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th>What</th>
              <th>From</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {all.map(([number, proposal]) => {
              const { text, limits } = proposalText(fleet, proposal, machineName);
              const alone = fleet.aloneFrom(number);
              const mine = proposal.by === me;
              const about: [string, string][] = [["proposal", String(number)]];
              return (
                <tr key={number}>
                  <td className="wrap">
                    {text}
                    {limits !== null && ` For how long: ${describeLimits(limits) || "until it's taken back"}.`}
                  </td>
                  <td className="muted">
                    {mine ? "You" : addressOf(fleet, proposal.by)}, {formatShortTime(proposal.time)}
                    {mine && (
                      <div className="field-hint">
                        {alone === null || now >= alone
                          ? "Somebody else who may do it has to agree"
                          : `Somebody else has to agree, or you alone from ${formatShortTime(alone)}`}
                      </div>
                    )}
                  </td>
                  <td className="actions">
                    {fleet.mayAgree(number, me, now) && (
                      <ConfirmButton small plain disabled={busy} confirmLabel="Confirm" onConfirm={() => void onChange("agree", about)}>
                        {mine ? "Go ahead alone" : "Agree"}
                      </ConfirmButton>
                    )}
                    {fleet.mayDrop(number, me, now) && (
                      <button type="button" className="btn btn-sm" disabled={busy} onClick={() => void onChange("drop", about)}>
                        {mine ? "Take back" : "Turn down"}
                      </button>
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      <span className="field-hint">
        Nothing is different until somebody else agrees. A proposal is over after 30 days, or once what it's about is changed
        otherwise.
      </span>
    </div>
  );
}

// Once something was proposed, at the top of the page: brought into view, as
// what was signed can be far below.
export function ProposedNote({ where }: { where: string }): JSX.Element {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => void ref.current?.scrollIntoView({ block: "nearest" }), []);
  return (
    <div ref={ref}>
      <Alert ok>Proposed. It counts once somebody else who may do it agrees: they're told, and find it {where}.</Alert>
    </div>
  );
}

// Beside what is about to be signed, if one person isn't enough for it.
export function TakesAnother({ fleet, me, when }: { fleet: Fleet; me: string; when: boolean }): JSX.Element | null {
  if (!when || fleet.second === null) return null;
  return (
    <p className="prose warn">
      This takes a second person: it's only proposed, and counts once somebody else who may do it agrees
      {fleet.owner === me && `, or once you go ahead alone, in ${hoursText(fleet.second.hours)}`}.
    </p>
  );
}

const MACHINES = [1, 2, 10, 50, 100, 500];
const HOURS = [24, 72, 168];

export function SecondPersonRule({ fleet, me, mayChange, busy, onChange }: {
  fleet: Fleet;
  me: string;
  mayChange: boolean;
  busy: boolean;
  onChange: Change;
}): JSX.Element | null {
  const now = { machines: String(fleet.second?.machines ?? "-"), hours: String(fleet.second?.hours ?? 24) };
  const [draft, setDraft] = useState<typeof now | null>(null);
  const { machines, hours } = draft ?? now;
  if (!mayChange && fleet.second === null) return null;
  const off = machines === "-";
  const changed = machines !== now.machines || (!off && hours !== now.hours);
  const fields: [string, string][] = [["machines", machines], ["hours", off ? "-" : hours]];
  const wanted = off ? null : { machines: Number(machines), hours: Number(hours) };
  // One that was set to something else stays on the list.
  const withNow = (all: number[], now: number | undefined): number[] =>
    now === undefined || all.includes(now) ? all : [...all, now].sort((a, b) => a - b);
  return (
    <div className="block" role="region" aria-label="Large changes">
      <span className="label">Large changes</span>
      {mayChange && (
        <div className="form-row">
          <label className="field">
            <span className="label faint">Take a second person</span>
            <select
              className="select"
              value={machines}
              disabled={busy}
              onChange={(event) => setDraft({ machines: event.target.value, hours })}
            >
              <option value="-">No</option>
              {withNow(MACHINES, fleet.second?.machines).map((count) => (
                <option key={count} value={count}>
                  {count === 1 ? "For any machine" : `From ${count} machines`}
                </option>
              ))}
            </select>
          </label>
          {!off && (
            <label className="field">
              <span className="label faint">Or the owner alone, after</span>
              <select
                className="select"
                value={hours}
                disabled={busy}
                onChange={(event) => setDraft({ machines, hours: event.target.value })}
              >
                {withNow(HOURS, fleet.second?.hours).map((count) => (
                  <option key={count} value={count}>
                    {hoursText(count)}
                  </option>
                ))}
              </select>
            </label>
          )}
        </div>
      )}
      <p className={changed ? "prose signs" : "field-hint"}>{ruleText(wanted)}</p>
      <TakesAnother fleet={fleet} me={me} when={changed && fleet.allows(me, "second-person", fields, unixSeconds()) === "with another"} />
      {mayChange && changed && (
        <div className="form-row tight">
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy}
            onClick={() => void onChange("second-person", fields).then((made) => made !== null && setDraft(null))}
          >
            {busy ? "Signing…" : "Save the rule"}
          </button>
          <button type="button" className="btn btn-ghost" disabled={busy} onClick={() => setDraft(null)}>
            Discard
          </button>
        </div>
      )}
    </div>
  );
}
