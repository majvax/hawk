// A machine's own page: how it's doing, who has access, its settings and what
// happened on it. Looking at it doesn't count as watching the machine.
import { type JSX, type ReactNode, useEffect, useMemo, useState } from "react";

import type { FleetEntry } from "../analytics/fleet.js";
import { formatBytes, formatDuration, formatRate } from "../analytics/metrics.js";
import type { Alerts } from "../analytics/useAlerts.js";
import { formatAgo, formatTime, getRecommended } from "../api.js";
import { may } from "../permissions.js";
import { type Feature, type Machine, hasFeature } from "../protocol.js";
import type { Said } from "../recommended.js";
import type { Identity } from "../security/keys.js";
import { useStepUp } from "../security/stepUp.js";
import { Dot, Segmented, Tag } from "../ui.js";
import type { Dashboard } from "../useDashboard.js";
import { ActivityTable } from "./Activity.js";
import { AlertBadge } from "./Alerts.js";
import { AnalyticsPanel, type ProcessEnding, ProcessesPanel, RANGE_SECONDS } from "./AnalyticsPanel.js";
import { ANSWER_TIMEOUT_MS, ConfigPanel } from "./ConfigPanel.js";
import { NotConnected, StepUpNeeded, isSecured } from "./Connection.js";
import { COLUMNS, type Column, Plot, SLICES, fullness, laneOf, latestOf, percent } from "./Fleet.js";
import { InventoryPanel } from "./InventoryPanel.js";
import { KeyStorage, MachineSettings, SharingPanel } from "./MachineAccess.js";
import { MachineAlertsPanel } from "./MachineAlerts.js";
import { PowerMenu } from "./Power.js";
import { type Part, partsOf } from "./Session.js";
import { TagEditor } from "./Tags.js";
import { accessName, accessTerms, statusText, statusTone } from "./machineText.js";

type PageTab = "overview" | "access" | "settings" | "activity";
type Detail = "analytics" | "processes" | "inventory";
type SettingsPart = "machine" | "alerts" | "config";

const DETAILS: Record<Detail, string> = {
  analytics: "Analytics",
  processes: "Processes",
  inventory: "Hardware and programs",
};

const has = (machine: Machine, feature: Feature): boolean => hasFeature(machine, feature);

// What there is to see of its health, for whoever looks.
function detailsOf(machine: Machine): Detail[] {
  if (!has(machine, "metrics")) return [];
  const details: Detail[] = [];
  if (may(machine, "health.numbers")) details.push("analytics");
  if (may(machine, "health.processes")) details.push("processes");
  if (may(machine, "health.hardware") || may(machine, "health.programs")) details.push("inventory");
  return details;
}

function settingsOf(machine: Machine): [SettingsPart, string][] {
  const parts: [SettingsPart, string][] = [];
  if (may(machine, "machine.rename") || may(machine, "machines.remove")) parts.push(["machine", "This machine"]);
  if (machine.owner || (may(machine, "alerts.see") && has(machine, "metrics"))) parts.push(["alerts", "Alerts"]);
  if (may(machine, "config.see") && has(machine, "config")) parts.push(["config", "Config"]);
  return parts;
}

function tabsOf(machine: Machine): [PageTab, string][] {
  // Until it's in a fleet, there's only putting it there.
  if (machine.fleet === null) return [];
  return [
    ["overview", "Overview"],
    ...(may(machine, "access.see") || may(machine, "access.share") ? [["access", "Access"] as [PageTab, string]] : []),
    ...(settingsOf(machine).length > 0 ? [["settings", "Settings"] as [PageTab, string]] : []),
    // Everyone's doings, for those who may see them; for the others, their own.
    ["activity", "Activity"],
  ];
}

export function MachinePage({
  dashboard,
  machine,
  identity,
  alerts,
  now,
  visible,
  onOpen,
  onHome,
  onLocalAlerts,
}: {
  dashboard: Dashboard;
  machine: Machine;
  identity: Identity;
  alerts: Alerts;
  now: number;
  visible: boolean;
  onOpen: (part?: Part) => void;
  onHome: () => void;
  onLocalAlerts: () => void; // those of this browser alone
}): JSX.Element {
  const { machines, sessionId, lookAt, stopView } = dashboard;
  const { id } = machine;
  const [tab, setTab] = useState<PageTab>("overview");
  const tabs = tabsOf(machine);
  const shown = tabs.some(([one]) => one === tab) ? tab : tabs[0]?.[0];
  const isOpen = sessionId === id;
  const parts = partsOf(machine);

  // What the page shows comes from the machine itself. A share for one visit
  // is used up by looking, so then only when they say so.
  const looks = visible && machine.online && machine.fleet !== null && !machine.singleView;
  useEffect(() => {
    if (sessionId === null) lookAt(looks ? id : null);
  }, [lookAt, looks, id, sessionId]);
  useEffect(() => () => lookAt(null), [lookAt]);

  const onConnect = (): void => onOpen();
  return (
    <>
      <div className="pane-head">
        <button type="button" className="crumb" onClick={onHome}>
          Machines <span aria-hidden>/</span>
        </button>
        <div className="pane-title">
          <h1>
            <span className="truncate">{machine.name}</span>
            <Dot tone={statusTone(machine)} />
            <span className="pane-status">
              {statusText(machine)}
              {!machine.online && machine.lastSeenAt !== null && `, seen ${formatAgo(machine.lastSeenAt, now)}`}
            </span>
            {isOpen && (
              <Tag tone="accent" solid>
                Live
              </Tag>
            )}
            <AlertBadge kinds={alerts.active[id]} />
          </h1>
        </div>
        <div className="pane-actions">
          {isOpen ? (
            <>
              <button type="button" className="btn btn-accent" onClick={onConnect}>
                Return
              </button>
              <button type="button" className="btn" onClick={stopView}>
                Disconnect
              </button>
            </>
          ) : (
            parts.map((part, index) => (
              <button
                key={part}
                type="button"
                className={index === 0 ? "btn btn-accent" : "btn"}
                disabled={!machine.online}
                onClick={() => onOpen(part)}
              >
                {part === "screen" ? "Connect" : part === "terminal" ? "Terminal" : "Files"}
              </button>
            ))
          )}
          <PowerMenu dashboard={dashboard} machine={machine} />
        </div>
      </div>
      {tabs.length > 0 && (
        <div className="pane-tabs" role="tablist">
          {tabs.map(([one, label]) => (
            <button key={one} type="button" role="tab" aria-selected={shown === one} onClick={() => setTab(one)}>
              {label}
            </button>
          ))}
        </div>
      )}
      {shown === "overview" && (
        <Overview dashboard={dashboard} machine={machine} machines={machines} now={now} onConnect={onConnect} />
      )}
      {shown === "access" && <SharingPanel machine={machine} identity={identity} />}
      {shown === "activity" && (
        <div className="pane-body">
          <ActivityTable machine={id} showMachine={false} />
        </div>
      )}
      {(shown === "settings" || shown === undefined) && (
        <Settings
          dashboard={dashboard}
          machine={machine}
          identity={identity}
          onConnect={onConnect}
          onRemoved={onHome}
          onLocalAlerts={onLocalAlerts}
        />
      )}
      {/* Without its own alerts, there are still those of this browser. */}
      {shown === "overview" && !settingsOf(machine).some(([part]) => part === "alerts") && (
        <div className="page-line">
          <span className="muted">This browser can warn you while a dashboard is open.</span>
          <button type="button" className="btn btn-sm" onClick={onLocalAlerts}>
            Alerts
          </button>
        </div>
      )}
    </>
  );
}

function Update({ dashboard, machine }: { dashboard: Dashboard; machine: Machine }): JSX.Element | null {
  const [installing, setInstalling] = useState<string | null>(null);
  const update = machine.updateAvailable;
  if (update == null) return null;
  return (
    <div className="page-line">
      <span>
        Hawk {update} is out <span className="muted">(it has {machine.version ?? "an older one"})</span>
      </span>
      <button
        type="button"
        className="btn btn-sm btn-accent"
        disabled={installing === update || !machine.online}
        title="The machine checks the release's signature before installing it, then restarts its agent"
        onClick={() => {
          setInstalling(update);
          dashboard.installUpdate(machine.id);
        }}
      >
        {installing === update ? "Installing…" : "Update"}
      </button>
    </div>
  );
}

function Overview({
  dashboard,
  machine,
  machines,
  now,
  onConnect,
}: {
  dashboard: Dashboard;
  machine: Machine;
  machines: Machine[];
  now: number;
  onConnect: () => void;
}): JSX.Element {
  const [detail, setDetail] = useState<Detail | null>(null);
  const requestStepUp = useStepUp();
  const details = detailsOf(machine);
  const { security, metrics, metricsActions } = dashboard;

  // Ending a process: who may, on a machine that does, once the view is
  // secured; the relay wants a step-up.
  const ending: ProcessEnding | null =
    dashboard.viewingId === machine.id &&
    machine.endProcess === true &&
    security?.kind === "secured" &&
    security.permissions.hasAsAny("health.end")
      ? {
          elevated: dashboard.elevated,
          onStepUp: () => void requestStepUp().then((ok) => ok && dashboard.elevate()),
          onEnd: (row) => dashboard.endProcess({ pid: row.pid, started: row.started }),
          result: dashboard.endProcessResult,
          clearResult: dashboard.clearEndProcessResult,
        }
      : null;

  if (detail !== null && details.includes(detail)) {
    return (
      <>
        <div className="page-line">
          <button type="button" className="crumb" onClick={() => setDetail(null)}>
            <span aria-hidden>‹</span> Overview
          </button>
          {details.length > 1 && (
            <Segmented
              small
              label="More of it"
              options={details.map((one) => [one, DETAILS[one]] as const)}
              value={detail}
              onChange={setDetail}
            />
          )}
        </div>
        <Health dashboard={dashboard} machine={machine} onConnect={onConnect}>
          {detail === "analytics" ? (
            <AnalyticsPanel
              metrics={metrics}
              actions={metricsActions}
              sparks={dashboard.sparks.series(machine.id)}
              history={may(machine, "health.history")}
            />
          ) : detail === "inventory" ? (
            <InventoryPanel
              machine={machine.name}
              hardware={may(machine, "health.hardware")}
              programs={may(machine, "health.programs")}
              metrics={metrics}
              actions={metricsActions}
            />
          ) : (
            <ProcessesPanel metrics={metrics} actions={metricsActions} ending={ending} />
          )}
        </Health>
      </>
    );
  }

  return (
    <>
      <Update dashboard={dashboard} machine={machine} />
      {details.length > 0 && !isSecured(dashboard, machine, dashboard.viewingId) && (
        <div className="tool-wrap page-state">
          <NotConnected dashboard={dashboard} machine={machine} onConnect={onConnect} />
        </div>
      )}
      <AtAGlance dashboard={dashboard} machine={machine} machines={machines} now={now} onDetail={setDetail} />
    </>
  );
}

const TILES: Record<Column, string> = { cpu: "Processor", mem: "Memory", net: "Network" };
const BUSIEST = 6;

// The numbers it sends each second, with the last hour behind them; its
// busiest processes; and what it is.
function AtAGlance({
  dashboard,
  machine,
  machines,
  now,
  onDetail,
}: {
  dashboard: Dashboard;
  machine: Machine;
  machines: Machine[];
  now: number;
  onDetail: (detail: Detail) => void;
}): JSX.Element {
  const { metrics, metricsActions: actions } = dashboard;
  const details = detailsOf(machine);
  const ready = isSecured(dashboard, machine, dashboard.viewingId) && metrics.enabled;
  const [numbers, processes] = [ready && details.includes("analytics"), ready && details.includes("processes")];
  const hardware = ready && may(machine, "health.hardware") && metrics.info?.inventory === true;
  const range = may(machine, "health.history") ? "1h" : "5m";
  const [slot, setSlot] = useState<number | null>(null);

  useEffect(() => {
    if (!ready) return;
    actions.watch(true);
    return () => actions.watch(false);
  }, [actions, ready]);
  useEffect(() => {
    if (!numbers) return;
    actions.history(range);
    const timer = window.setInterval(() => actions.history(range), 60_000);
    return () => window.clearInterval(timer);
  }, [actions, numbers, range]);
  useEffect(() => {
    if (!processes) return;
    actions.processes();
    const timer = window.setInterval(() => actions.processes(), 5_000);
    return () => window.clearInterval(timer);
  }, [actions, processes]);
  useEffect(() => {
    if (hardware) actions.inventory();
  }, [actions, hardware]);

  const seconds = RANGE_SECONDS[range] / SLICES;
  const end = Math.floor(Math.floor(now / 1000 / seconds) * seconds);
  const entry: FleetEntry = { ...metrics, refused: null };
  const lane = useMemo(() => laneOf(entry, range, end), [metrics, range, end]);
  const { latest, info, inventory } = metrics;
  const when =
    slot === null
      ? null
      : new Date((end - RANGE_SECONDS[range] * (1 - slot / (SLICES - 1))) * 1000).toLocaleTimeString([], {
          hour: "2-digit",
          minute: "2-digit",
        });
  const busiest = useMemo(
    () => [...(metrics.processes?.rows ?? [])].sort((a, b) => b.cpu - a.cpu || b.memory - a.memory).slice(0, BUSIEST),
    [metrics.processes],
  );
  const about: Partial<Record<Column, string>> =
    latest === null
      ? {}
      : {
          cpu: info === null ? "" : `${info.cpu.cores} cores, ${info.cpu.threads} threads`,
          mem: `${formatBytes(latest.mem_used)} of ${formatBytes(latest.mem_total)}`,
          net: `${formatRate(latest.net_rx)} in, ${formatRate(latest.net_tx)} out`,
        };
  const volumes = [...(latest?.volumes ?? [])]
    .filter(({ total }) => total > 0)
    .map((volume) => ({ ...volume, share: (volume.total - volume.free) / volume.total }))
    .sort((a, b) => b.share - a.share);
  const terms = accessTerms(machine);
  const model = [inventory?.maker, inventory?.model].filter(Boolean).join(" ");
  const system = inventory?.os ?? info?.os ?? "";
  const facts: [string, ReactNode][] = [
    ["Name on its network", machine.hostname],
    ...(model === "" ? [] : [["Model", model] as [string, ReactNode]]),
    ...(system === "" ? [] : [["System", system] as [string, ReactNode]]),
    ...(inventory == null || inventory.cpu.name === "" ? [] : [["Processor", inventory.cpu.name] as [string, ReactNode]]),
    ...(latest === null ? [] : [["Up for", formatDuration(latest.uptime)] as [string, ReactNode]]),
    ...(machine.online || machine.lastSeenAt === null
      ? []
      : [["Last seen", formatTime(machine.lastSeenAt)] as [string, ReactNode]]),
    ["Your access", accessName(machine)],
    ...(terms === "" ? [] : [["Share ends", terms] as [string, ReactNode]]),
    ...(machine.owner ? [] : [["Owner", machine.ownerEmail] as [string, ReactNode]]),
    ...(machine.viewers === null
      ? []
      : [["Watching now", machine.viewers.length === 0 ? "nobody" : machine.viewers.join(", ")] as [string, ReactNode]]),
    ...(machine.version == null ? [] : [["Hawk", machine.version] as [string, ReactNode]]),
    ...(machine.owner ? [["Its key", <KeyStorage key="key" storage={machine.keyStorage} />] as [string, ReactNode]] : []),
    ...(machine.tags === undefined
      ? []
      : [["Your tags", <TagEditor key="tags" machine={machine} machines={machines} />] as [string, ReactNode]]),
  ];

  return (
    <>
      {numbers && latest !== null && (
        <div className="page-tiles">
          {COLUMNS.map((column) => (
            <div key={column.id} className="fleet-tile">
              <span className="label">{TILES[column.id]}</span>
              <Plot
                column={column}
                values={lane[column.id]}
                latest={latestOf(latest)[column.id]}
                top={column.id === "net" ? Math.max(1024, ...lane.net.filter(Number.isFinite)) : 100}
                slot={slot}
                when={when}
                seconds={seconds}
                onPoint={setSlot}
              />
              <span className="fleet-sub truncate">{about[column.id]}</span>
            </div>
          ))}
          <div className="fleet-tile">
            <span className="label">{volumes.length === 1 ? "Disk" : "Disks"}</span>
            <div className="page-disks">
              {volumes.slice(0, 3).map((volume) => (
                <div key={volume.name} className="disk">
                  <span className="truncate">{volume.label === "" ? volume.name : `${volume.label} (${volume.name})`}</span>
                  <span className="num">{percent(volume.share * 100)}</span>
                  <span className={`usage-track tone-${fullness(volume.share)}`} aria-hidden>
                    <span style={{ width: `${(volume.share * 100).toFixed(1)}%` }} />
                  </span>
                  <span className="num muted">
                    {formatBytes(volume.free)} free of {formatBytes(volume.total)}
                  </span>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}
      {numbers && latest !== null && (
        <div className="page-line">
          <span className="muted">Graphics, temperatures and every disk{range === "1h" ? ", up to 90 days back" : ""}</span>
          <button type="button" className="btn btn-sm" onClick={() => onDetail("analytics")}>
            Analytics
          </button>
        </div>
      )}
      <div className="page-halves">
        {processes && (
          <section aria-label="Busiest processes">
            <div className="half-head">
              <span className="label">Busiest processes</span>
              <button type="button" className="link" onClick={() => onDetail("processes")}>
                {metrics.processes === null ? "All of them" : `All ${metrics.processes.rows.length}`}
              </button>
            </div>
            <table className="busiest">
              <tbody>
                {busiest.map((row) => (
                  <tr key={`${row.pid}-${row.started}`}>
                    <td className="truncate" title={row.name}>
                      {row.name}
                    </td>
                    <td className="num">{row.cpu.toFixed(1)}%</td>
                    <td className="num muted">{formatBytes(row.memory)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>
        )}
        <section aria-label="The machine">
          <div className="half-head">
            <span className="label">The machine</span>
            {details.includes("inventory") && (
              <button type="button" className="link" onClick={() => onDetail("inventory")}>
                Hardware and programs
              </button>
            )}
          </div>
          <dl className="facts">
            {facts.map(([label, value]) => (
              <div key={label}>
                <dt>{label}</dt>
                <dd>{value}</dd>
              </div>
            ))}
          </dl>
        </section>
      </div>
    </>
  );
}

function Settings({
  dashboard,
  machine,
  identity,
  onConnect,
  onRemoved,
  onLocalAlerts,
}: {
  dashboard: Dashboard;
  machine: Machine;
  identity: Identity;
  onConnect: () => void;
  onRemoved: () => void;
  onLocalAlerts: () => void;
}): JSX.Element {
  const parts = machine.fleet === null ? [] : settingsOf(machine);
  const [chosen, setChosen] = useState<SettingsPart>("machine");
  const part = parts.some(([one]) => one === chosen) ? chosen : (parts[0]?.[0] ?? "machine");
  return (
    <>
      {parts.length > 1 && (
        <div className="page-line">
          <Segmented label="Settings of" options={parts} value={part} onChange={setChosen} />
        </div>
      )}
      {part === "machine" && (
        <MachineSettings
          machine={machine}
          identity={identity}
          enrollmentCheck={dashboard.enrollmentChecks[machine.id]}
          onRemoved={onRemoved}
        />
      )}
      {part === "alerts" && (
        <MachineAlertsPanel
          machine={machine}
          metrics={dashboard.metrics}
          actions={dashboard.metricsActions}
          secured={isSecured(dashboard, machine, dashboard.viewingId)}
          onHere={onLocalAlerts}
          notConnected={<NotConnected dashboard={dashboard} machine={machine} onConnect={onConnect} />}
        />
      )}
      {part === "config" && <Config dashboard={dashboard} machine={machine} onConnect={onConnect} />}
    </>
  );
}

// What the machine tells of its health: read-only, so no second factor is
// asked for.
function Health({
  dashboard,
  machine,
  onConnect,
  children,
}: {
  dashboard: Dashboard;
  machine: Machine;
  onConnect: () => void;
  children: ReactNode;
}): JSX.Element {
  const secured = isSecured(dashboard, machine, dashboard.viewingId);
  return (
    <div className="tool-wrap">
      {!secured && <NotConnected dashboard={dashboard} machine={machine} onConnect={onConnect} />}
      {secured && !dashboard.metrics.enabled && (
        <div className="empty">
          This machine's config has its analytics off.
        </div>
      )}
      {secured && dashboard.metrics.enabled && children}
    </div>
  );
}

// Its config. Reading it needs no second
// factor; changes do, and the machine checks each one.
function Config({
  dashboard,
  machine,
  onConnect,
}: {
  dashboard: Dashboard;
  machine: Machine;
  onConnect: () => void;
}): JSX.Element {
  const secured = isSecured(dashboard, machine, dashboard.viewingId);
  // A machine too old to send its config never shows the editor.
  const supported = machine.config === true;
  const mayChange = may(machine, "config.change");
  const { config, requestConfig, saveConfig } = dashboard;
  // Bumped by Try again; a load the machine never answers stops waiting.
  const [attempt, setAttempt] = useState(0);
  const [loadTimedOut, setLoadTimedOut] = useState(false);
  const waiting = secured && supported && config === null;
  const [byRelay, setByRelay] = useState<Said>({});

  // Without it, Hawk's own recommendations still show.
  useEffect(() => {
    getRecommended().then(setByRelay, () => {});
  }, []);

  // Fresh whenever the tab is opened on a live view.
  useEffect(() => {
    if (secured && supported) requestConfig();
  }, [secured, supported, requestConfig, attempt]);

  useEffect(() => {
    setLoadTimedOut(false);
    if (!waiting) return;
    const timer = window.setTimeout(() => setLoadTimedOut(true), ANSWER_TIMEOUT_MS);
    return () => window.clearTimeout(timer);
  }, [waiting, attempt]);

  return (
    <div className="tool-wrap">
      {!secured && <NotConnected dashboard={dashboard} machine={machine} onConnect={onConnect} />}
      {secured && !supported && (
        <div className="empty">
          This machine's agent is too old to show its config here. Update it, or edit config.toml on the machine.
        </div>
      )}
      {secured && supported && mayChange && !dashboard.elevated && (
        <StepUpNeeded dashboard={dashboard} what="Changing the config" />
      )}
      {waiting && !loadTimedOut && <div className="empty">Loading the config…</div>}
      {waiting && loadTimedOut && (
        <div className="empty tool-connect">
          <span>No answer from the machine.</span>
          <button type="button" className="btn btn-sm" onClick={() => setAttempt((count) => count + 1)}>
            Try again
          </button>
        </div>
      )}
      {secured && supported && config !== null && (
        <ConfigPanel
          config={config}
          editable={mayChange && dashboard.elevated && config.writable}
          byRelay={byRelay}
          onSave={saveConfig}
        />
      )}
    </div>
  );
}
