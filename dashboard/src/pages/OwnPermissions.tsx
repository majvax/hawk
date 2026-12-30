// Whether groups from above reach a fleet, or a machine. With only permissions
// of its own, those ticked still do, and the owner always does.
import { type JSX, useState } from "react";

import { comingTo, listed, ownFields } from "../groups.js";
import { summary } from "../permissions.js";
import type { Fleet, Own, Place } from "../security/fleet.js";
import { type Made, unixSeconds } from "../security/lists.js";
import { TakesAnother } from "./Proposals.js";

export function OwnPermissions({
  fleet,
  place,
  name,
  me,
  busy,
  onChange,
}: {
  fleet: Fleet;
  place: Place;
  name: string;
  me: string;
  busy: boolean;
  onChange: (kind: string, fields: [string, string][]) => Promise<Made | null>;
}): JSX.Element | null {
  // undefined while it's as it was.
  const [draft, setDraft] = useState<Own | undefined>(undefined);
  const now = unixSeconds();
  const said = fleet.own(place);
  // Nothing is above the top one.
  if (said === null) return null;
  const { own: before, above } = said;
  const mayChange = fleet.permissions(me, `fleet:${above}`, now).has("access.own");
  if (!mayChange && before === null) return null;

  const own = draft === undefined ? before : draft;
  const after = fleet.withOwn(place, own);
  const groups = comingTo(fleet, place).map(({ id, group, from }) => {
    const was = fleet.reaches(id, group.covers, place);
    return {
      id,
      group,
      from,
      was,
      is: after.reaches(id, group.covers, place),
      // Given, it's for good; taken away, now is enough.
      mine: mayChange && fleet.mayKeepOut(me, group, above, now, was ? now : null),
    };
  });
  const out = groups.filter((one) => one.was && !one.is).map(({ group }) => group.name ?? "");
  const into = groups.filter((one) => !one.was && one.is).map(({ group }) => group.name ?? "");
  const fields = ownFields(place, own);
  const changed = String(fields) !== String(ownFields(place, before));
  const allowed = changed ? fleet.allows(me, "own", fields, now) : null;
  const leaves =
    me !== fleet.owner &&
    fleet.permissions(me, place, now).list().length > 0 &&
    after.permissions(me, place, now).list().length === 0;

  // At first it keeps those they can't keep out, and what they reach it by.
  const close = (): void => {
    const kept = groups.filter(({ group, mine }) => !mine || group.people.has(me)).map(({ id }) => id);
    setDraft(before ?? new Set(kept));
  };
  const toggle = (id: string, on: boolean): void =>
    setDraft(new Set(on ? [...(own ?? []), id] : [...(own ?? [])].filter((other) => other !== id)));

  return (
    <div className="block" role="region" aria-label="Permissions from above">
      <span className="label">Permissions from above</span>
      <label className={mayChange ? "check" : "check off"}>
        <input
          type="checkbox"
          checked={own !== null}
          disabled={!mayChange || busy}
          onChange={(event) => (event.target.checked ? close() : setDraft(null))}
        />
        Own permissions only
      </label>
      <span className="field-hint">
        Groups that cover what {name} is in don't reach it then, nor do those made later. The fleet's owner always does, and
        its settings still come from above.
      </span>
      {own !== null && (
        <div className="field" role="group" aria-label="These still reach it">
          <span className="label faint">These still reach it</span>
          {groups.length === 0 && <span className="muted">No group covers what it's in.</span>}
          {groups.map(({ id, group, from, mine }) => (
            <label key={id} className={mine ? "check" : "check off"}>
              <input
                type="checkbox"
                checked={own.has(id)}
                disabled={!mine || busy}
                onChange={(event) => toggle(id, event.target.checked)}
              />
              <span className="truncate">{group.name}</span>
              <span className="faint">
                {fleet.fleets.get(from)?.name} · {summary(group.permissions.list())}
              </span>
            </label>
          ))}
          {mayChange && groups.some(({ mine }) => !mine) && (
            <span className="field-hint">
              Whether a group reaches it is up to those who may say so where the group is from, and have all that it gives.
            </span>
          )}
        </div>
      )}
      {(out.length > 0 || into.length > 0) && (
        <div className="signs" role="status">
          {out.length > 0 && (
            <p className={leaves ? "prose warn" : "prose"}>
              {listed(out)} won't reach {name} any more{leaves && ", and neither will you"}.
            </p>
          )}
          {into.length > 0 && (
            <p className="prose">
              {listed(into)} will reach {name}.
            </p>
          )}
        </div>
      )}
      <TakesAnother fleet={fleet} me={me} when={allowed === "with another"} />
      {changed && allowed === null && (
        <span className="warn">That's up to those who have all that these groups give, where they're from.</span>
      )}
      {mayChange && changed && (
        <div className="form-row tight">
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy || allowed === null}
            onClick={() => void onChange("own", fields).then((made) => made !== null && setDraft(undefined))}
          >
            {busy ? "Signing…" : "Save"}
          </button>
          <button type="button" className="btn btn-ghost" disabled={busy} onClick={() => setDraft(undefined)}>
            Discard
          </button>
        </div>
      )}
    </div>
  );
}
