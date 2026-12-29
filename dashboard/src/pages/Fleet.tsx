// The overview: every machine at a glance. Totals first, then a lane for
// each machine, all on the same stretch of time, then their disks. Pointing
// at any chart shows every machine at that moment.
//
// The numbers come from the machines themselves, end to end encrypted
// (analytics/fleet.ts): the relay passes them on and can't read them.
import { type JSX, type KeyboardEvent, type PointerEvent, useEffect, useId, useMemo, useState } from "react";

import type { FleetEntry, FleetState } from "../analytics/fleet.js";
import { type Volume, areaPath, current, fleetTotals, roundBytes, slices } from "../analytics/fleetNumbers.js";
import { type MetricsRange, type Sample, formatBytes, formatDuration, formatRate } from "../analytics/metrics.js";
import { sparkLabel } from "../analytics/sparkline.js";
import type { Alerts } from "../analytics/useAlerts.js";
import { may } from "../permissions.js";
import type { Machine } from "../protocol.js";
import { Dot, Segmented, Tag } from "../ui.js";
import { AlertBadge } from "./Alerts.js";
import { RANGE_SECONDS, type Series, fromHistory, liveSeries } from "./AnalyticsPanel.js";
import { accessName, accessTerms, presence, statusText, statusTone } from "./Machines.js";

const RANGES: readonly (readonly [MetricsRange, string])[] = [
  ["5m", "Live"],
  ["1h", "1 h"],
  ["24h", "24 h"],
  ["7d", "7 d"],
  ["30d", "30 d"],
  ["90d", "90 d"],
];

// How many slices of time a lane shows.
const SLICES = 120;
const WIDTH = 240;
const HEIGHT = 44;

const percent = (value: number): string => `${Math.round(value)}%`;

type Column = "cpu" | "mem" | "net";

const COLUMNS: readonly { id: Column; label: string; format: (value: number) => string }[] = [
  { id: "cpu", label: "CPU", format: percent },
  { id: "mem", label: "Memory", format: percent },
  { id: "net", label: "Network", format: formatRate },
];

type Lane = Record<Column, number[]>;

const latestOf = (sample: Sample): Record<Column, number> => ({
  cpu: sample.cpu,
  mem: sample.mem_total > 0 ? (sample.mem_used / sample.mem_total) * 100 : 0,
  net: sample.net_rx + sample.net_tx,
});

const NO_LANE: Lane = { cpu: [], mem: [], net: [] };

function laneOf(entry: FleetEntry | undefined, range: MetricsRange, now: number): Lane {
  if (entry === undefined) return NO_LANE;
  const history = entry.history[range];
  // The machine's clock, not this one's, says when its last samples were.
  const end = range === "5m" && entry.latest !== null ? Math.floor(entry.latest.t / 1000) : now;
  let series: Series;
  if (range === "5m") series = liveSeries(history, entry.live, end);
  else if (history !== undefined) series = fromHistory(history);
  else return NO_LANE;
  const total = entry.info?.memory ?? entry.latest?.mem_total ?? 0;
  const cut = { start: end - RANGE_SECONDS[range], end, count: SLICES, step: series.step };
  return {
    cpu: slices(series.t, series.cpu, cut),
    mem: total > 0 ? slices(series.t, series.mem.map((used) => (used / total) * 100), cut) : [],
    net: slices(series.t, series.rx.map((rx, i) => rx + (series.tx[i] ?? 0)), cut),
  };
}

function Tile({
  label,
  value,
  unit,
  sub,
  share,
  tone,
}: {
  label: string;
  value: string;
  unit?: string;
  sub: string;
  share?: number; // 0 to 1, as a meter
  tone?: string;
}): JSX.Element {
  return (
    <div className="fleet-tile">
      <span className="label">{label}</span>
      <span className="fleet-figure">
        {value}
        {unit !== undefined && <small>{unit}</small>}
      </span>
      <span className="fleet-sub truncate" title={sub}>
        {sub}
      </span>
      {share !== undefined && (
        <span className={`usage-track tone-${tone ?? "accent"}`} aria-hidden>
          <span style={{ width: `${(Math.min(1, share) * 100).toFixed(1)}%` }} />
        </span>
      )}
    </div>
  );
}

const fullness = (share: number): "ok" | "warn" | "err" => (share > 0.92 ? "err" : share > 0.8 ? "warn" : "ok");

function Plot({
  column,
  values,
  latest,
  top,
  slot,
  when,
  seconds,
  onPoint,
}: {
  column: (typeof COLUMNS)[number];
  values: number[];
  latest: number | null; // right now, rather than on average since the last slice
  top: number;
  slot: number | null; // the slice pointed at, in any lane
  when: string | null; // and its time
  seconds: number; // per slice
  onPoint: (slot: number | null) => void;
}): JSX.Element {
  const id = useId().replace(/:/g, "");
  const { line, area } = useMemo(() => areaPath(values, WIDTH, HEIGHT, top), [values, top]);
  const at = slot === null ? undefined : values[slot];
  const shown = slot === null ? (latest ?? undefined) : at;
  const move = (event: PointerEvent): void => {
    const box = event.currentTarget.getBoundingClientRect();
    const share = (event.clientX - box.left) / box.width;
    onPoint(Math.max(0, Math.min(SLICES - 1, Math.round(share * (SLICES - 1)))));
  };
  const cursor = slot === null ? null : { left: `${(slot / (SLICES - 1)) * 100}%` };
  return (
    <div className={`lane-plot lane-${column.id}`}>
      <span className="lane-value num">
        <span className="lane-label">
          <span className="label">{column.label}</span> {when !== null && <span className="muted">{when}</span>}
        </span>
        {shown !== undefined && Number.isFinite(shown) ? column.format(shown) : "–"}
      </span>
      <div className="lane-chart" onPointerMove={move} onPointerDown={move} onPointerLeave={() => onPoint(null)}>
        <svg
          viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
          preserveAspectRatio="none"
          role="img"
          aria-label={sparkLabel(column.label, values, column.format, seconds)}
        >
          <defs>
            <linearGradient id={id} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="currentColor" stopOpacity={0.32} />
              <stop offset="100%" stopColor="currentColor" stopOpacity={0.02} />
            </linearGradient>
          </defs>
          <path d={area} fill={`url(#${id})`} />
          <path d={line} className="lane-line" vectorEffect="non-scaling-stroke" />
        </svg>
        {cursor !== null && <i className="lane-cursor" style={cursor} />}
        {cursor !== null && at !== undefined && Number.isFinite(at) && (
          <i className="lane-point" style={{ ...cursor, bottom: `${top > 0 ? Math.min(1, at / top) * 100 : 0}%` }} />
        )}
      </div>
    </div>
  );
}

// Why a lane is empty.
function silence(machine: Machine, entry: FleetEntry | undefined, able: boolean): string {
  if (!machine.online) return machine.lastSeenAt === null ? "Hasn't connected yet" : "Offline";
  if (machine.fleet === null) return "Not in your fleet yet: open it to add it";
  if (!may(machine, "health.numbers")) return "Its owner hasn't shared its numbers with you";
  if (machine.singleView) return "Shared for one visit: its numbers are in it";
  if (entry?.refused != null) return `No numbers: ${entry.refused}`;
  if (!able) return "Update the relay to see its numbers here";
  return "Waiting for its numbers…";
}

function DiskRow({ volume, onSelect }: { volume: Volume; onSelect: (id: string) => void }): JSX.Element {
  const { machine, name, label, used, total, share } = volume;
  return (
    <button type="button" className="disk" onClick={() => onSelect(machine.id)}>
      <span className="truncate">
        {machine.name} <span className="muted">{label === "" ? name : `${label} (${name})`}</span>
      </span>
      <span className="num">{percent(share * 100)}</span>
      <span className={`usage-track tone-${fullness(share)}`} aria-hidden>
        <span style={{ width: `${(share * 100).toFixed(1)}%` }} />
      </span>
      <span className="num muted">
        {formatBytes(total - used)} free of {formatBytes(total)}
      </span>
    </button>
  );
}

export function FleetPage({
  machines,
  filtered,
  fleet,
  able,
  viewingId,
  alerts,
  now,
  visible,
  onWatch,
  onSelect,
  onConnect,
  onAdd,
}: {
  machines: Machine[]; // those found, when looking for some
  filtered: boolean;
  fleet: FleetState;
  able: boolean; // whether the relay can pass on every machine's numbers
  viewingId: string | null;
  alerts: Alerts;
  now: number;
  visible: boolean;
  onWatch: (range: MetricsRange | null) => void;
  onSelect: (id: string) => void;
  onConnect: (machine: Machine) => void;
  onAdd: () => void;
}): JSX.Element {
  const [range, setRange] = useState<MetricsRange>("1h");
  const [slot, setSlot] = useState<number | null>(null);

  // Only while someone can see it: a tab in the background asks for nothing.
  useEffect(() => {
    const tell = (): void => onWatch(visible && !document.hidden ? range : null);
    tell();
    document.addEventListener("visibilitychange", tell);
    return () => document.removeEventListener("visibilitychange", tell);
  }, [onWatch, range, visible]);
  useEffect(() => () => onWatch(null), [onWatch]);

  const totals = useMemo(() => fleetTotals(machines, fleet), [machines, fleet]);
  // The history changes rarely; the time only matters to a slice.
  const seconds = RANGE_SECONDS[range] / SLICES;
  const end = Math.floor(Math.floor(now / 1000 / seconds) * seconds);
  const lanes = useMemo(
    () => new Map(machines.map((machine) => [machine.id, machine.online ? laneOf(fleet[machine.id], range, end) : NO_LANE])),
    [machines, fleet, range, end],
  );
  // One scale for all of them, or a quiet machine would look as busy as
  // the busiest.
  const busiestNet = Math.max(0, ...[...lanes.values()].flatMap((lane) => lane.net.filter(Number.isFinite)));
  const tops: Record<Column, number> = { cpu: 100, mem: 100, net: roundBytes(busiestNet) };

  const start = end - RANGE_SECONDS[range];
  const pointed = slot === null ? null : start + (slot / (SLICES - 1)) * RANGE_SECONDS[range];
  const when =
    pointed === null
      ? null
      : new Date(pointed * 1000).toLocaleString([], {
          ...(RANGE_SECONDS[range] > 86400 ? { day: "numeric", month: "short" } : {}),
          hour: "2-digit",
          minute: "2-digit",
          ...(range === "5m" ? { second: "2-digit" } : {}),
        });
  const onKeyDown = (event: KeyboardEvent): void => {
    if (event.target !== event.currentTarget) return;
    if (event.key === "Escape") setSlot(null);
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const step = event.key === "ArrowLeft" ? -1 : 1;
    setSlot((before) => Math.max(0, Math.min(SLICES - 1, (before ?? SLICES) + step)));
  };

  const share = (used: number, total: number): number => (total > 0 ? used / total : 0);
  const fullest = totals.volumes[0];
  const waiting = "No numbers yet";
  const [memory, storage] = [share(totals.memoryUsed, totals.memoryTotal), share(totals.storageUsed, totals.storageTotal)];

  return (
    <div className="overview fleet">
      <div className="overview-head">
        <h1>Overview</h1>
        {machines.length > 0 && <Segmented options={RANGES} value={range} onChange={setRange} label="Time shown" />}
        <button type="button" className="btn" onClick={onAdd}>
          Add machine
        </button>
      </div>

      {machines.length === 0 && filtered ? (
        <p className="pane-body prose">No machine matches.</p>
      ) : machines.length === 0 ? (
        <div className="pane-body">
          <div className="block">
            <h2>No machines yet</h2>
            <p className="prose">
              Add a machine by enrolling it with a one-time code, or ask someone on this relay to share one of
              theirs with your account.
            </p>
            <div>
              <button type="button" className="btn btn-primary" onClick={onAdd}>
                Add machine
              </button>
            </div>
          </div>
        </div>
      ) : (
        <>
          <div className="fleet-tiles">
            <Tile
              label="Online"
              value={String(totals.online)}
              unit={`of ${totals.machines}`}
              sub={totals.online === totals.machines ? "All of them" : `${totals.machines - totals.online} offline`}
              share={share(totals.online, totals.machines)}
            />
            <Tile
              label="CPU"
              value={totals.cpu === null ? "–" : String(Math.round(totals.cpu))}
              unit={totals.cpu === null ? undefined : "%"}
              sub={totals.busiest === null ? waiting : `Busiest: ${totals.busiest.machine.name}, ${percent(totals.busiest.cpu)}`}
              share={(totals.cpu ?? 0) / 100}
            />
            <Tile
              label="Memory"
              value={totals.reporting === 0 ? "–" : String(Math.round(memory * 100))}
              unit={totals.reporting === 0 ? undefined : "%"}
              sub={totals.reporting === 0 ? waiting : `${formatBytes(totals.memoryUsed)} of ${formatBytes(totals.memoryTotal)}`}
              share={memory}
              tone="accent-2"
            />
            <Tile
              label="Storage"
              value={totals.reporting === 0 ? "–" : String(Math.round(storage * 100))}
              unit={totals.reporting === 0 ? undefined : "%"}
              sub={fullest === undefined ? waiting : `Fullest: ${fullest.machine.name} ${fullest.name}, ${percent(fullest.share * 100)}`}
              share={storage}
              tone={fullness(storage)}
            />
            <Tile
              label="Network"
              value={totals.reporting === 0 ? "–" : formatBytes(totals.rx + totals.tx).split(" ")[0] ?? "0"}
              unit={totals.reporting === 0 ? undefined : `${formatBytes(totals.rx + totals.tx).split(" ")[1]}/s`}
              sub={totals.reporting === 0 ? waiting : `${formatRate(totals.rx)} in, ${formatRate(totals.tx)} out`}
            />
          </div>

          <section
            className="lanes"
            tabIndex={0}
            role="group"
            aria-label="Machines over time. Left and right arrows move through it."
            onKeyDown={onKeyDown}
            onBlur={() => setSlot(null)}
          >
            <div className="lanes-head">
              <span className="label">{machines.length === 1 ? "Machine" : "Machines"}</span>
              {COLUMNS.map((column) => (
                <span key={column.id} className="lanes-scale num">
                  <span className="label">{column.label}</span>
                  <span className="muted">
                    {when === null
                      ? `0 to ${column.id === "net" ? `${formatBytes(tops.net, 0)}/s` : percent(tops[column.id])}`
                      : when}
                  </span>
                </span>
              ))}
              <span />
            </div>
            {machines.map((machine) => {
              const entry = fleet[machine.id];
              const lane = lanes.get(machine.id) ?? NO_LANE;
              const sample = current(machine, fleet);
              const drawn = lane.cpu.some(Number.isFinite);
              const terms = accessTerms(machine);
              const watching = machine.viewers ?? [];
              const about = [
                sample === null ? presence(machine, now) : `up ${formatDuration(sample.uptime)}`,
                ...(machine.owner ? [] : [`${accessName(machine)}, ${machine.ownerEmail}`]),
                ...(watching.length > 0 ? [`watched by ${watching.join(", ")}`] : []),
              ].join(" · ");
              return (
                <div key={machine.id} className={machine.online ? "lane" : "lane lane-off"}>
                  <button type="button" className="lane-name" onClick={() => onSelect(machine.id)}>
                    <span className="cell">
                      <Dot tone={statusTone(machine)} title={statusText(machine)} />
                      <b className="truncate">{machine.name}</b>
                      {machine.id === viewingId && <Tag tone="accent">Live</Tag>}
                      {machine.fleet === null && <Tag tone="warn">Not added</Tag>}
                      {terms !== "" && <Tag tone="warn">{terms}</Tag>}
                      <AlertBadge kinds={alerts.active[machine.id]} />
                    </span>
                    <span className="lane-about truncate" title={`${machine.hostname} · ${about}`}>
                      {about}
                    </span>
                  </button>
                  {drawn ? (
                    COLUMNS.map((column) => (
                      <Plot
                        key={column.id}
                        column={column}
                        values={lane[column.id]}
                        latest={sample === null ? null : latestOf(sample)[column.id]}
                        top={tops[column.id]}
                        slot={slot}
                        when={when}
                        seconds={seconds}
                        onPoint={setSlot}
                      />
                    ))
                  ) : (
                    <span className="lane-silent">{silence(machine, entry, able)}</span>
                  )}
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={!machine.online || machine.id === viewingId}
                    onClick={() => onConnect(machine)}
                  >
                    {machine.id === viewingId ? "Live" : "Connect"}
                  </button>
                </div>
              );
            })}
          </section>

          {totals.volumes.length > 0 && (
            <section className="disks" aria-label="Disks">
              <div className="disks-head">
                <span className="label">Disks</span>
                <span className="faint">the fullest first</span>
              </div>
              <div className="disks-list">
                {totals.volumes.map((volume) => (
                  <DiskRow key={`${volume.machine.id} ${volume.name}`} volume={volume} onSelect={onSelect} />
                ))}
              </div>
            </section>
          )}
        </>
      )}
    </div>
  );
}
