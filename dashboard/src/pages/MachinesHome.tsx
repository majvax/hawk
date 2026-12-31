// Every machine: at a glance with their charts and disks, or as a list in
// groups. Both show the ones looked for.
import { type JSX, useEffect, useMemo, useState } from "react";

import type { MetricsRange } from "../analytics/metrics.js";
import type { Alerts } from "../analytics/useAlerts.js";
import {
  type MachineFilter,
  NO_FILTER,
  type Only,
  filterMachines,
  isFiltering,
  needsAttention,
  tagCounts,
  toggleTag,
} from "../machineFilter.js";
import { type FleetNames, type GroupBy, fleetNames, groupMachines } from "../machineGroups.js";
import type { Machine } from "../protocol.js";
import { toBase64 } from "../security/crypto.js";
import type { Identity } from "../security/keys.js";
import { readList } from "../security/lists.js";
import { Dot, Segmented } from "../ui.js";
import type { Dashboard } from "../useDashboard.js";
import { FleetOverview, MachineList, RANGES } from "./Fleet.js";

const VIEWS = [
  ["overview", "Overview"],
  ["list", "List"],
] as const;
type View = (typeof VIEWS)[number][0];

const GROUPS = [
  ["fleet", "Fleet"],
  ["tag", "Tag"],
  ["none", "None"],
] as const;

// With fewer than this and nothing to choose by, there's nothing to look for.
const MANY = 6;

// A choice this browser remembers.
function useKept<T extends string>(key: string, options: readonly (readonly [T, string])[], first: T): [T, (value: T) => void] {
  const [value, setValue] = useState<T>(() => {
    try {
      const kept = window.localStorage.getItem(key);
      return options.find(([option]) => option === kept)?.[0] ?? first;
    } catch {
      return first;
    }
  });
  const keep = (next: T): void => {
    setValue(next);
    try {
      window.localStorage.setItem(key, next);
    } catch {
      // Not remembered, then.
    }
  };
  return [value, keep];
}

// What each machine's fleet is called, from the lists.
function useFleetNames(identity: Identity, machines: Machine[], wanted: boolean): FleetNames {
  const [names, setNames] = useState<FleetNames>(new Map());
  const lists = [...new Set(machines.flatMap(({ fleet }) => fleet ?? []))].sort().join(" ");
  useEffect(() => {
    if (!wanted || lists === "") return;
    let gone = false;
    const me = toBase64(identity.publicKey);
    void Promise.allSettled(lists.split(" ").map((id) => readList(identity, id))).then((read) => {
      if (gone) return;
      // One that can't be read leaves its machines under whose they are.
      setNames(new Map(read.flatMap((list) => (list.status === "fulfilled" ? [...fleetNames(list.value.fleet, me)] : []))));
    });
    return () => {
      gone = true;
    };
  }, [identity, lists, wanted]);
  return names;
}

function Filters({
  machines,
  filter,
  alerting,
  onChange,
}: {
  machines: Machine[];
  filter: MachineFilter;
  alerting: (id: string) => boolean;
  onChange: (filter: MachineFilter) => void;
}): JSX.Element | null {
  const tags = tagCounts(machines);
  if (machines.length < MANY && tags.length === 0 && !isFiltering(filter)) return null;
  const only: [Only, string, number][] = [
    ["attention", "Needs attention", machines.filter((machine) => needsAttention(machine, alerting(machine.id))).length],
    ["offline", "Offline", machines.filter(({ online }) => !online).length],
  ];
  const chosen = (tag: string): boolean => filter.tags.some((other) => other.toLowerCase() === tag.toLowerCase());
  return (
    <div className="home-filter" role="search">
      <input
        className="input"
        type="search"
        placeholder="Find by name, owner or tag"
        aria-label="Find a machine by name, owner or tag"
        value={filter.text}
        onChange={(event) => onChange({ ...filter, text: event.target.value })}
        onKeyDown={(event) => event.key === "Escape" && onChange(NO_FILTER)}
      />
      <div className="chips">
        {only
          .filter(([which, , count]) => count > 0 || filter.only === which)
          .map(([which, label, count]) => (
            <button
              key={which}
              type="button"
              className="chip"
              aria-pressed={filter.only === which}
              onClick={() => onChange({ ...filter, only: filter.only === which ? null : which })}
            >
              {label} <span className="num">{count}</span>
            </button>
          ))}
        {tags.map(({ tag, count }) => (
          <button
            key={tag}
            type="button"
            className="chip"
            aria-pressed={chosen(tag)}
            onClick={() => onChange({ ...filter, tags: toggleTag(filter.tags, tag) })}
          >
            #{tag} <span className="num">{count}</span>
          </button>
        ))}
        {isFiltering(filter) && (
          <button type="button" className="chip chip-add" onClick={() => onChange(NO_FILTER)}>
            Show all
          </button>
        )}
      </div>
    </div>
  );
}

export function MachinesHome({
  dashboard,
  identity,
  alerts,
  now,
  visible,
  onSelect,
  onConnect,
  onTerminal,
  onReturn,
  onAdd,
}: {
  dashboard: Dashboard;
  identity: Identity;
  alerts: Alerts;
  now: number;
  visible: boolean;
  onSelect: (id: string) => void;
  onConnect: (machine: Machine) => void;
  onTerminal: (machine: Machine) => void;
  onReturn: () => void; // to the open one
  onAdd: () => void;
}): JSX.Element {
  const { machines, sessionId, watchFleet } = dashboard;
  const [view, setView] = useKept<View>("hawk.machines.view", VIEWS, "overview");
  const [by, setBy] = useKept<GroupBy>("hawk.machines.by", GROUPS, "fleet");
  const [range, setRange] = useState<MetricsRange>("1h");
  const [filter, setFilter] = useState(NO_FILTER);
  const alerting = (id: string): boolean => (alerts.active[id] ?? []).length > 0;
  const found = useMemo(() => filterMachines(machines, filter, alerting), [machines, filter, alerts.active]);
  const names = useFleetNames(identity, machines, visible && view === "list" && by === "fleet");
  const groups = useMemo(() => groupMachines(found, by, names), [found, by, names]);
  const open = machines.find(({ id }) => id === sessionId);
  const online = machines.filter((machine) => machine.online).length;
  // The list has one stretch of time: it's for finding a machine.
  const shownRange = view === "overview" ? range : "1h";

  // Only while someone can see it: a tab in the background asks for nothing.
  useEffect(() => {
    const tell = (): void => watchFleet(visible && !document.hidden ? shownRange : null);
    tell();
    document.addEventListener("visibilitychange", tell);
    return () => document.removeEventListener("visibilitychange", tell);
  }, [watchFleet, shownRange, visible]);
  useEffect(() => () => watchFleet(null), [watchFleet]);

  const shown = {
    machines: found,
    fleet: dashboard.fleet,
    able: dashboard.fleetAble,
    range: shownRange,
    openId: sessionId,
    alerts,
    now,
    onSelect,
    onConnect,
    onTerminal,
  };

  return (
    <div className="overview fleet">
      <div className="overview-head">
        <h1>Machines</h1>
        {machines.length > 0 && (
          <>
            <Segmented options={VIEWS} value={view} onChange={setView} label="Shown as" />
            <span className="muted home-count">
              {online} of {machines.length} online
            </span>
          </>
        )}
        <span className="home-space" />
        {open !== undefined && (
          <button type="button" className="btn btn-live" onClick={onReturn}>
            <Dot tone="accent" />
            <span className="truncate">{open.name}</span>
          </button>
        )}
        {machines.length > 0 && view === "overview" && (
          <Segmented options={RANGES} value={range} onChange={setRange} label="Time shown" />
        )}
        {machines.length > 0 && view === "list" && (
          <span className="home-by">
            <span className="label">Grouped by</span>
            <Segmented options={GROUPS} value={by} onChange={setBy} label="Grouped by" />
          </span>
        )}
        <button type="button" className="btn" onClick={onAdd}>
          Add machine
        </button>
      </div>
      <Filters machines={machines} filter={filter} alerting={alerting} onChange={setFilter} />

      {machines.length === 0 ? (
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
      ) : found.length === 0 ? (
        <p className="pane-body prose">No machine matches.</p>
      ) : view === "overview" ? (
        <FleetOverview {...shown} />
      ) : (
        <MachineList {...shown} groups={groups} />
      )}
    </div>
  );
}
