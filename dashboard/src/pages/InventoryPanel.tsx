// A machine's hardware and programs: what it's made of and what's installed on it.
// Asked for when the tab opens, and not kept anywhere.
import { type JSX, useEffect, useMemo, useState } from "react";

import { csvName, type Inventory, type ProgramKey, programsCsv, sortPrograms } from "../analytics/inventory.js";
import { formatBytes, type MetricsState } from "../analytics/metrics.js";
import { saveText } from "../setupFile.js";
import { Metric } from "../ui.js";
import type { MetricsActions } from "../useDashboard.js";

const COLUMNS: [ProgramKey, string, string][] = [
  ["name", "Name", ""],
  ["version", "Version", ""],
  ["size", "Size", "num"],
  ["installed", "Installed", "num hide-narrow"],
];

const DISK_KINDS = { nvme: "NVMe", ssd: "SSD", hdd: "Hard disk" };

// All of them is a lot to draw.
const SOME = 200;

function Hardware({ inventory }: { inventory: Inventory }): JSX.Element {
  const { cpu } = inventory;
  const facts: [string, string[]][] = [
    ["Computer", [[inventory.maker, inventory.model].filter(Boolean).join(" ")]],
    ["System", [inventory.os, inventory.arch]],
    ["Processor", [cpu.name, `${cpu.cores} cores, ${cpu.threads} threads`]],
    ["Memory", [formatBytes(inventory.memory)]],
    ["Graphics", inventory.graphics],
    ["Disks", inventory.disks.map((disk) => `${disk.model || "Disk"}, ${formatBytes(disk.size)} ${DISK_KINDS[disk.kind]}`)],
    ["Board", [inventory.board]],
    ["Firmware", [inventory.firmware]],
  ];
  return (
    <div className="hardware">
      {facts
        .filter(([, lines]) => lines.some((line) => line !== ""))
        .map(([label, lines]) => (
          <Metric key={label} label={label}>
            {lines.map((line, at) => (
              <span key={at}>{line}</span>
            ))}
          </Metric>
        ))}
    </div>
  );
}

export function InventoryPanel({
  machine,
  hardware,
  programs,
  metrics,
  actions,
}: {
  machine: string;
  // Which of it they may see.
  hardware: boolean;
  programs: boolean;
  metrics: MetricsState;
  actions: MetricsActions;
}): JSX.Element {
  const [sort, setSort] = useState<{ key: ProgramKey; descending: boolean }>({ key: "name", descending: false });
  const [filter, setFilter] = useState("");
  const [needed, setNeeded] = useState(false);
  const [all, setAll] = useState(false);

  // Its first answer to being watched says whether it can.
  const able = metrics.info?.inventory;
  useEffect(() => {
    actions.watch(true);
    return () => actions.watch(false);
  }, [actions]);
  useEffect(() => {
    if (able === true) actions.inventory();
  }, [actions, able]);

  const { inventory } = metrics;
  const found = useMemo(
    () => sortPrograms(inventory?.programs ?? [], { ...sort, filter, needed }),
    [inventory, sort, filter, needed],
  );

  if (metrics.info !== null && able !== true) {
    return <div className="empty">This machine's Hawk can't tell what's in it yet. Update it to use this.</div>;
  }
  if (inventory === null) return <div className="empty">{metrics.error ?? "Asking the machine…"}</div>;

  const shown = all ? found : found.slice(0, SOME);
  const others = inventory.programs.filter((program) => program.needed === true).length;
  const total = inventory.programs.length - (needed ? 0 : others);
  return (
    <div className="processes">
      {hardware && <Hardware inventory={inventory} />}
      <div className="processes-head" hidden={!programs}>
        <input
          className="input"
          type="search"
          placeholder="Filter programs"
          value={filter}
          onChange={(event) => setFilter(event.target.value)}
          aria-label="Filter programs"
        />
        {others > 0 && (
          <label className="check">
            <input type="checkbox" checked={needed} onChange={(event) => setNeeded(event.target.checked)} />
            With the {others} that others need
          </label>
        )}
        <span className="num muted">
          {found.length === total ? total : `${found.length} of ${total}`} programs
        </span>
        <button
          type="button"
          className="btn btn-sm"
          disabled={found.length === 0}
          onClick={() => saveText(csvName(machine), programsCsv(found), "text/csv")}
        >
          Save as CSV
        </button>
      </div>
      {inventory.more > 0 && (
        <div className="processes-note">{inventory.more} more are installed than fit in the machine's answer.</div>
      )}
      <div className="table-wrap" hidden={!programs}>
        <table className="table processes-table">
          <thead>
            <tr>
              {COLUMNS.map(([key, label, className]) => (
                <th
                  key={key}
                  className={className}
                  aria-sort={sort.key === key ? (sort.descending ? "descending" : "ascending") : "none"}
                >
                  <button
                    type="button"
                    className="th-sort"
                    onClick={() =>
                      setSort((before) => ({
                        key,
                        descending: before.key === key ? !before.descending : key === "size" || key === "installed",
                      }))
                    }
                  >
                    {label}
                    {sort.key === key && <span aria-hidden>{sort.descending ? " ↓" : " ↑"}</span>}
                  </button>
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {shown.map((program, at) => (
              <tr key={at}>
                <td className="program">
                  <span className="truncate" title={program.about}>
                    {program.name}
                    {program.about !== undefined && program.about !== "" && <span className="muted"> {program.about}</span>}
                  </span>
                </td>
                <td className="version muted">
                  <span className="truncate" title={program.version}>
                    {program.version || "—"}
                  </span>
                </td>
                <td className="num">{program.size === undefined ? "—" : formatBytes(program.size)}</td>
                <td className="num muted hide-narrow">
                  {program.installed === undefined ? "—" : new Date(program.installed * 1000).toLocaleDateString()}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {found.length > shown.length && (
        <div>
          <button type="button" className="btn btn-sm" onClick={() => setAll(true)}>
            Show the other {found.length - shown.length}
          </button>
        </div>
      )}
    </div>
  );
}
