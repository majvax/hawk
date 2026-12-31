// All of a machine's health: its charts, its processes, and what it's made
// of. On its own page, and beside its screen.
import type { JSX, ReactNode } from "react";

import { may } from "../permissions.js";
import { type Machine, hasFeature } from "../protocol.js";
import { useStepUp } from "../security/stepUp.js";
import { Segmented } from "../ui.js";
import type { Dashboard } from "../useDashboard.js";
import { AnalyticsPanel, type ProcessEnding, ProcessesPanel } from "./AnalyticsPanel.js";
import { NotConnected, isSecured } from "./Connection.js";
import { InventoryPanel } from "./InventoryPanel.js";

export type Detail = "analytics" | "processes" | "inventory";

const NAMES: Record<Detail, string> = {
  analytics: "Analytics",
  processes: "Processes",
  inventory: "Hardware and programs",
};

// What there is to see of it, for whoever looks.
export function detailsOf(machine: Machine): Detail[] {
  if (!hasFeature(machine, "metrics")) return [];
  const details: Detail[] = [];
  if (may(machine, "health.numbers")) details.push("analytics");
  if (may(machine, "health.processes")) details.push("processes");
  if (may(machine, "health.hardware") || may(machine, "health.programs")) details.push("inventory");
  return details;
}

export function Details({
  dashboard,
  machine,
  detail,
  before,
  onDetail,
  onConnect,
}: {
  dashboard: Dashboard;
  machine: Machine;
  detail: Detail;
  before?: ReactNode; // on the line with the choice
  onDetail: (detail: Detail) => void;
  onConnect: () => void;
}): JSX.Element {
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

  return (
    <>
      {(before !== undefined || details.length > 1) && (
        <div className="page-line">
          {before}
          {details.length > 1 && (
            <Segmented
              small
              label="More of it"
              options={details.map((one) => [one, NAMES[one]] as const)}
              value={detail}
              onChange={onDetail}
            />
          )}
        </div>
      )}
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
        <div className="empty">This machine's config has its analytics off.</div>
      )}
      {secured && dashboard.metrics.enabled && children}
    </div>
  );
}
