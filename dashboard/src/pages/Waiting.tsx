// What's new and doesn't count yet, on a machine or on those of a fleet.
import type { JSX } from "react";

import { formatShortTime } from "../api.js";
import { counted, listed } from "../groups.js";
import type { Machine } from "../protocol.js";
import { waitsOn, waitsText } from "../waiting.js";

export function Waiting({ machines, one = false }: { machines: readonly Machine[]; one?: boolean }): JSX.Element | null {
  const all = waitsOn(machines);
  if (all.length === 0) return null;
  return (
    <div className="block" role="region" aria-label="Waiting">
      <div className="block-head">
        <span className="label">Waiting</span>
        <span className="num faint">{all.length}</span>
      </div>
      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th>What's new</th>
              <th>From</th>
              {!one && <th>On</th>}
              <th>Counts</th>
            </tr>
          </thead>
          <tbody>
            {all.map(({ change, machines: on }) => (
              <tr key={change.number}>
                <td title={change.people.join(", ")}>{waitsText(change)}</td>
                <td>{change.by}</td>
                {!one && (
                  <td className="muted" title={listed(on.map(({ name }) => name))}>
                    {on.length === 1 ? on[0]!.name : counted(on.length, "machine")}
                  </td>
                )}
                <td className="muted">
                  {change.until === null ? "once accepted at the machine" : `from ${formatShortTime(change.until)}`}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <span className="field-hint">
        To stop any of it, take it back: that counts at once. To have it now, someone at the machine accepts it, with
        “hawk-setup” on Windows and “sudo hawk-agent waiting” on Linux.
      </span>
    </div>
  );
}
