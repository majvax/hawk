// An open machine: its screen, with a terminal or its files beside it, or one
// of those alone. Without the screen, the machine captures nothing.
import { type JSX, type ReactNode, Suspense, lazy, useEffect } from "react";

import type { Account } from "../accounts.js";
import { may, mayAs, mayOpenTerminals, mayUseFiles, mayWithPassword, takesPassword } from "../permissions.js";
import { type Machine, hasFeature } from "../protocol.js";
import { Dot } from "../ui.js";
import type { Dashboard } from "../useDashboard.js";
import { NotConnected, StepUpNeeded, isSecured } from "./Connection.js";
import { FilesPanel } from "./FilesPanel.js";
import { Viewer } from "./Viewer.js";
import { statusText, statusTone } from "./machineText.js";

// xterm.js is most of a terminal's weight, and most visits never open one:
// it's loaded the first time a terminal is shown.
const ShellPanel = lazy(() => import("./ShellPanel.js").then((module) => ({ default: module.ShellPanel })));

export type Tool = "terminal" | "files";
export type Part = "screen" | Tool;

// What this account may open of a machine; first what Connect leads to.
export function partsOf(machine: Machine): Part[] {
  if (machine.fleet === null) return [];
  const parts: Part[] = [];
  if (may(machine, "screen.watch") && hasFeature(machine, "screen")) parts.push("screen");
  if (mayOpenTerminals(machine) && hasFeature(machine, "shell")) parts.push("terminal");
  if (mayUseFiles(machine) && hasFeature(machine, "files")) parts.push("files");
  return parts;
}

const NAMES: Record<Part, string> = { screen: "Screen", terminal: "Terminal", files: "Files" };

const FILES = ["files.see", "files.get", "files.send"] as const;

// With its password, if it takes one: it's only ever chosen once that was right.
const mayFilesAs = (machine: Machine, name: (typeof FILES)[number], account: Account): boolean =>
  mayAs(machine, name, account) || takesPassword(machine, name, account);

export function Session({
  dashboard,
  machine,
  tool,
  shown,
  onTool,
  onPage,
  onEnd,
  onConnect,
}: {
  dashboard: Dashboard;
  machine: Machine | null;
  tool: Tool | null; // beside the screen
  shown: boolean;
  onTool: (tool: Tool | null) => void;
  onPage: () => void;
  onEnd: () => void;
  onConnect: (machine: Machine) => void;
}): JSX.Element {
  const parts = machine === null ? [] : partsOf(machine);
  const screen = dashboard.screenShown && parts.includes("screen");
  const isOn = (part: Part): boolean => (part === "screen" ? screen : tool === part);
  const onlyOne = Number(screen) + Number(tool !== null) === 1;

  const toggle = (part: Part): void => {
    if (machine === null) return;
    if (part === "screen") dashboard.startView(machine.id, screen ? "tools" : "screen");
    else onTool(tool === part ? null : part);
  };

  return (
    <div className="session" hidden={!shown || machine === null}>
      {machine !== null && (
        <div className="session-bar">
          <button type="button" className="session-back" title="Its page. This stays open" onClick={onPage}>
            <span aria-hidden>‹</span>
            <Dot tone={machine.online ? "accent" : statusTone(machine)} title={statusText(machine)} />
            <b className="truncate">{machine.name}</b>
          </button>
          <span className="session-space" />
          {parts.map((part) => (
            <button
              key={part}
              type="button"
              aria-pressed={isOn(part)}
              // Something has to be open.
              disabled={isOn(part) && onlyOne}
              onClick={() => toggle(part)}
            >
              {NAMES[part]}
            </button>
          ))}
          <button type="button" className="session-end" onClick={onEnd}>
            Disconnect
          </button>
        </div>
      )}
      <div className={["session-body", screen && tool !== null && "both"].filter(Boolean).join(" ")}>
        {/* Always here: the canvas the frames are drawn into lives in it. */}
        <Viewer
          dashboard={dashboard}
          shown={shown && screen}
          selected={machine}
          viewing={machine}
          status={dashboard.status}
          onConnect={onConnect}
        />
        {machine !== null && (
          <div className="session-side" hidden={tool === null}>
            {tool === "files" && (
              <FilesTool dashboard={dashboard} machine={machine} onConnect={onConnect}>
                {(connected) => (
                  <FilesPanel
                    files={dashboard.files}
                    actions={dashboard.fileActions}
                    connected={connected}
                    see={mayFilesAs(machine, "files.see", dashboard.files.account)}
                    get={mayFilesAs(machine, "files.get", dashboard.files.account)}
                    send={mayFilesAs(machine, "files.send", dashboard.files.account)}
                    any={FILES.some((name) => mayAs(machine, name, "any"))}
                    withPassword={FILES.some((name) => mayWithPassword(machine, name))}
                  />
                )}
              </FilesTool>
            )}
            <ShellTool dashboard={dashboard} machine={machine} shown={shown && tool === "terminal"} onConnect={onConnect} />
          </div>
        )}
      </div>
    </div>
  );
}

// The Files tab: the panel once connected; transfers stay on show while the
// view is down, so they can be seen waiting to resume.
function FilesTool({
  dashboard,
  machine,
  onConnect,
  children,
}: {
  dashboard: Dashboard;
  machine: Machine;
  onConnect: (machine: Machine) => void;
  children: (connected: boolean) => ReactNode;
}): JSX.Element {
  const connected = isSecured(dashboard, machine, dashboard.viewingId) && dashboard.files.enabled && dashboard.elevated;
  const watching = dashboard.viewingId === machine.id;
  const hasTransfers = watching && dashboard.files.transfers.length > 0;

  // Fresh listing whenever the tab is opened on a live view.
  const { list } = dashboard.fileActions;
  useEffect(() => {
    if (connected) list();
  }, [connected, list]);

  return (
    <div className="tool-wrap">
      {!isSecured(dashboard, machine, dashboard.viewingId) && (
        <NotConnected dashboard={dashboard} machine={machine} onConnect={onConnect} />
      )}
      {isSecured(dashboard, machine, dashboard.viewingId) && !dashboard.files.enabled && (
        <div className="empty">This machine doesn't allow file transfer. Its owner can turn it on in its config.</div>
      )}
      {isSecured(dashboard, machine, dashboard.viewingId) && dashboard.files.enabled && !dashboard.elevated && (
        <StepUpNeeded dashboard={dashboard} what="Transferring files" />
      )}
      {(connected || hasTransfers) && children(connected)}
    </div>
  );
}

// The terminals. Their panel stays mounted while the view has shells, so
// a look at the files or the machine's page keeps every terminal's scrollback.
function ShellTool({
  dashboard,
  machine,
  shown,
  onConnect,
}: {
  dashboard: Dashboard;
  machine: Machine;
  shown: boolean;
  onConnect: (machine: Machine) => void;
}): JSX.Element {
  const { shells, shellActions } = dashboard;
  const secured = isSecured(dashboard, machine, dashboard.viewingId);
  const live = secured && shells.enabled && dashboard.elevated;
  return (
    <div className="tool-wrap" hidden={!shown}>
      {!secured && <NotConnected dashboard={dashboard} machine={machine} onConnect={onConnect} />}
      {secured && !shells.enabled && (
        <div className="empty">This machine doesn't allow shells. Its owner can turn them on in its config.</div>
      )}
      {secured && shells.enabled && !dashboard.elevated && <StepUpNeeded dashboard={dashboard} what="Opening a shell" />}
      {(live || shells.shells.length > 0) && (
        <Suspense fallback={<div className="empty">Loading the terminal…</div>}>
          <ShellPanel
            key={machine.id}
            machineId={machine.id}
            shells={shells}
            actions={shellActions}
            connected={live}
            visible={shown}
            anyAccount={mayAs(machine, "terminal.open", "any")}
            withPassword={mayWithPassword(machine, "terminal.open")}
          />
        </Suspense>
      )}
    </div>
  );
}
