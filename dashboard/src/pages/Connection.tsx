// What a part of a page that works over a view of the machine shows until
// that's up and confirmed.
import type { JSX } from "react";

import type { Machine } from "../protocol.js";
import { useStepUp } from "../security/stepUp.js";
import type { Dashboard, ViewSecurity } from "../useDashboard.js";

// How long whatever is asked of a machine waits for its answer.
export const ANSWER_TIMEOUT_MS = 10_000;

// Where a view stands, for a tab that needs one and doesn't have it yet.
function connectionStatus(security: ViewSecurity | null, online: boolean): string {
  if (!online) return "The machine is offline.";
  switch (security?.kind) {
    case "rejected":
      return `This connection was refused: ${security.reason}.`;
    case "untrusted":
      return "This machine's key couldn't be verified.";
    case "failed":
      return `The connection couldn't be secured: ${security.message}`;
    default:
      return "Securing the connection…";
  }
}

// Whether the view of `machine` is up and end-to-end secured.
export function isSecured(dashboard: Dashboard, machine: Machine, viewingId: string | null): boolean {
  return (
    viewingId === machine.id &&
    machine.online &&
    dashboard.status === "open" &&
    dashboard.security?.kind === "secured"
  );
}

// A way to connect, or where the connection stands.
export function NotConnected({
  dashboard,
  machine,
  onConnect,
}: {
  dashboard: Dashboard;
  machine: Machine;
  onConnect: (machine: Machine) => void;
}): JSX.Element {
  const { machines, viewingId, sessionId, security } = dashboard;
  if (viewingId === machine.id) return <div className="empty">{connectionStatus(security, machine.online)}</div>;
  if (!machine.online) return <div className="empty">The machine is offline.</div>;
  // There's one open at a time.
  const other = machines.find(({ id }) => id === sessionId);
  return (
    <div className="empty tool-connect">
      <span>
        {other !== undefined
          ? `You're connected to ${other.name}: this shows once you disconnect from it.`
          : machine.singleView
            ? "It's shared with you for one visit, which looking uses up."
            : "Connect to this machine to use it."}
      </span>
      <button type="button" className="btn btn-sm" onClick={() => onConnect(machine)}>
        {other !== undefined ? "Connect here instead" : "Connect"}
      </button>
    </div>
  );
}

// Over a secured view the session hasn't stepped up for: files and shells
// wait for a fresh code.
export function StepUpNeeded({ dashboard, what }: { dashboard: Dashboard; what: string }): JSX.Element {
  const requestStepUp = useStepUp();
  return (
    <div className="empty tool-connect">
      <span>{what} needs a fresh code from your authenticator.</span>
      <button
        type="button"
        className="btn btn-sm btn-accent"
        onClick={() => void requestStepUp().then((ok) => ok && dashboard.elevate())}
      >
        Confirm
      </button>
    </div>
  );
}
