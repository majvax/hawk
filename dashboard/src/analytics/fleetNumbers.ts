// What the overview says about all the machines together: totals, and each
// machine's history cut into the same slices of time, so that charts under
// one another line up. Nothing here draws; pages/Fleet.tsx does.
import type { Machine } from "../protocol.js";
import type { FleetState } from "./fleet.js";
import type { Sample } from "./metrics.js";

// The mean of the values in each of `count` equal slices of [start, end],
// NaN where the machine has none: it was off then.
export function slices(
  t: readonly number[],
  values: readonly number[],
  { start, end, count, step }: { start: number; end: number; count: number; step: number },
): number[] {
  const sums = new Array<number>(count).fill(0);
  const seen = new Array<number>(count).fill(0);
  const width = (end - start) / count;
  for (let i = 0; i < t.length; i += 1) {
    const time = t[i] ?? 0;
    const value = values[i] ?? Number.NaN;
    if (time < start || time > end || !Number.isFinite(value)) continue;
    const slot = Math.min(count - 1, Math.floor((time - start) / width));
    sums[slot] = (sums[slot] ?? 0) + value;
    seen[slot] = (seen[slot] ?? 0) + 1;
  }
  const out = sums.map((sum, i) => ((seen[i] ?? 0) > 0 ? sum / (seen[i] ?? 1) : Number.NaN));
  // Points further apart than a slice leave empty ones between them, which
  // isn't the machine being off: that takes more than a few steps.
  const reach = Math.max(1, Math.ceil((step * 3) / width));
  let last = -1;
  for (let i = 0; i < count; i += 1) {
    if ((seen[i] ?? 0) === 0) continue;
    if (last >= 0 && i - last > 1 && i - last <= reach) {
      const from = out[last] ?? 0;
      const to = out[i] ?? 0;
      for (let j = last + 1; j < i; j += 1) out[j] = from + ((to - from) * (j - last)) / (i - last);
    }
    last = i;
  }
  return out;
}

// The line through the slices and the area under it, in a width × height
// box. A slice without a value breaks both.
export function areaPath(
  values: readonly number[],
  width: number,
  height: number,
  top: number,
): { line: string; area: string } {
  let line = "";
  let area = "";
  let run: string[] = [];
  let first = 0;
  const x = (i: number): string => ((i / Math.max(1, values.length - 1)) * width).toFixed(1);
  const flush = (last: number): void => {
    // One slice alone is a short dash, or it wouldn't show.
    if (run.length === 1) run.push(`${(Number(x(last)) + 1).toFixed(1)},${run[0]?.split(",")[1] ?? height}`);
    if (run.length > 0) {
      const path = `M${run.join("L")}`;
      line += path;
      area += `${path}L${run.at(-1)?.split(",")[0]},${height}L${x(first)},${height}Z`;
    }
    run = [];
  };
  values.forEach((value, i) => {
    if (!Number.isFinite(value)) {
      flush(i - 1);
      return;
    }
    if (run.length === 0) first = i;
    const share = top > 0 ? Math.min(1, Math.max(0, value / top)) : 0;
    run.push(`${x(i)},${(height - share * height).toFixed(1)}`);
  });
  flush(values.length - 1);
  return { line, area };
}

// 3.2 MB/s -> 5 MB/s: a round top for an axis in bytes.
export function roundBytes(value: number): number {
  let unit = 1;
  while (value / unit >= 1000) unit *= 1024;
  for (const step of [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000]) if (value <= step * unit) return step * unit;
  return 1024 * unit;
}

export interface Volume {
  machine: Machine;
  name: string;
  label: string;
  total: number;
  used: number;
  // Used, 0 to 1.
  share: number;
}

export interface FleetTotals {
  machines: number;
  online: number;
  // How many of them these numbers are from.
  reporting: number;
  cpu: number | null; // the mean, in percent
  busiest: { machine: Machine; cpu: number } | null;
  memoryUsed: number;
  memoryTotal: number;
  storageUsed: number;
  storageTotal: number;
  rx: number;
  tx: number;
  // Every disk of every machine, the fullest first.
  volumes: Volume[];
}

// A machine's newest sample, if it's online: after that it's only what it
// was doing before it left.
export function current(machine: Machine, fleet: FleetState): Sample | null {
  return machine.online ? (fleet[machine.id]?.latest ?? null) : null;
}

export function fleetTotals(machines: readonly Machine[], fleet: FleetState): FleetTotals {
  const totals: FleetTotals = {
    machines: machines.length,
    online: machines.filter((machine) => machine.online).length,
    reporting: 0,
    cpu: null,
    busiest: null,
    memoryUsed: 0,
    memoryTotal: 0,
    storageUsed: 0,
    storageTotal: 0,
    rx: 0,
    tx: 0,
    volumes: [],
  };
  let load = 0;
  for (const machine of machines) {
    const sample = current(machine, fleet);
    if (sample === null) continue;
    totals.reporting += 1;
    load += sample.cpu;
    if (totals.busiest === null || sample.cpu > totals.busiest.cpu) totals.busiest = { machine, cpu: sample.cpu };
    totals.memoryUsed += sample.mem_used;
    totals.memoryTotal += sample.mem_total;
    totals.rx += sample.net_rx;
    totals.tx += sample.net_tx;
    for (const { name, label, total, free } of sample.volumes) {
      if (total <= 0) continue;
      const used = total - free;
      totals.storageUsed += used;
      totals.storageTotal += total;
      totals.volumes.push({ machine, name, label, total, used, share: used / total });
    }
  }
  if (totals.reporting > 0) totals.cpu = load / totals.reporting;
  totals.volumes.sort((a, b) => b.share - a.share);
  return totals;
}
