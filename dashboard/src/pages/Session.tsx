// An open machine: its screen, with a terminal, its files or its health beside
// it, or one of those alone. Without the screen, the machine captures nothing.
import { type JSX, type ReactNode, Suspense, lazy, useEffect, useState, useSyncExternalStore } from "react";

import type { Account } from "../accounts.js";
import { may, mayAs, mayOpenTerminals, mayUseFiles, mayWithPassword, takesPassword } from "../permissions.js";
import { type Machine, hasFeature } from "../protocol.js";
import { Dot } from "../ui.js";
import type { Dashboard } from "../useDashboard.js";
import { NotConnected, StepUpNeeded, isSecured } from "./Connection.js";
import { type Detail, Details, detailsOf } from "./Details.js";
import { FilesPanel } from "./FilesPanel.js";
import { Viewer } from "./Viewer.js";
import { statusText, statusTone } from "./machineText.js";

// xterm.js is most of a terminal's weight, and most visits never open one:
// it's loaded the first time a terminal is shown.
const ShellPanel = lazy(() => import("./ShellPanel.js").then((module) => ({ default: module.ShellPanel })));

export type Tool = "terminal" | "files" | "analytics";
export type Part = "screen" | Tool;

// What this account may open a machine for; first what Connect leads to.
export function partsOf(machine: Machine): Part[] {
  if (machine.fleet === null) return [];
  const parts: Part[] = [];
  if (may(machine, "screen.watch") && hasFeature(machine, "screen")) parts.push("screen");
  if (mayOpenTerminals(machine) && hasFeature(machine, "shell")) parts.push("terminal");
  if (mayUseFiles(machine) && hasFeature(machine, "files")) parts.push("files");
  return parts;
}

const NAMES: Record<Part, string> = { screen: "Screen", terminal: "Terminal", files: "Files", analytics: "Analytics" };

// Where there's no room for two side by side.
const NARROW = window.matchMedia("(max-width: 860px)");

function useNarrow(): boolean {
  return useSyncExternalStore(
    (onChange) => {
      NARROW.addEventListener("change", onChange);
      return () => NARROW.removeEventListener("change", onChange);
    },
    () => NARROW.matches,
  );
}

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
  const parts: Part[] = machine === null ? [] : partsOf(machine);
  if (machine !== null && detailsOf(machine).length > 0) parts.push("analytics");
  const narrow = useNarrow();
  const screen = dashboard.screenShown && parts.includes("screen") && !(narrow && tool !== null);
  const isOn = (part: Part): boolean => (part === "screen" ? screen : tool === part);
  const onlyOne = Number(screen) + Number(tool !== null) === 1;

  const toggle = (part: Part): void => {
    if (machine === null) return;
    const [showScreen, showTool] =
      part === "screen"
        ? [narrow || !screen, narrow ? null : tool]
        : [!narrow && screen, !narrow && tool === part ? null : part];
    // Something has to be open.
    if (!showScreen && showTool === null) return;
    if (showScreen !== dashboard.screenShown) dashboard.startView(machine.id, showScreen ? "screen" : "tools");
    onTool(showTool);
  };

  return (
    // Always here: the canvas the frames are drawn into lives in it.
    <Viewer
      dashboard={dashboard}
      open={shown && machine !== null}
      shown={screen}
      viewing={machine}
      onEnd={onEnd}
      back={
        machine !== null && (
          <button type="button" className="session-back" title="Its page. This stays open" onClick={onPage}>
            <span aria-hidden>‹</span>
            <Dot tone={machine.online ? "accent" : statusTone(machine)} title={statusText(machine)} />
            <b className="truncate">{machine.name}</b>
          </button>
        )
      }
      parts={parts.map((part) => (
        <button
          key={part}
          type="button"
          aria-pressed={isOn(part)}
          title={isOn(part) && onlyOne ? "Something has to be open" : undefined}
          onClick={() => toggle(part)}
        >
          {NAMES[part]}
        </button>
      ))}
      side={
        machine === null ? null : (
          <Side dashboard={dashboard} machine={machine} tool={tool} shown={shown} onConnect={onConnect} />
        )
      }
      hasSide={tool !== null}
    />
  );
}

function Side({
  dashboard,
  machine,
  tool,
  shown,
  onConnect,
}: {
  dashboard: Dashboard;
  machine: Machine;
  tool: Tool | null;
  shown: boolean;
  onConnect: (machine: Machine) => void;
}): JSX.Element {
  const [chosen, setChosen] = useState<Detail>("analytics");
  const details = detailsOf(machine);
  const detail = details.includes(chosen) ? chosen : details[0];
  return (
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
      {tool === "analytics" && shown && detail !== undefined && (
        <Details
          dashboard={dashboard}
          machine={machine}
          detail={detail}
          onDetail={setChosen}
          onConnect={() => onConnect(machine)}
        />
      )}
      <ShellTool dashboard={dashboard} machine={machine} shown={shown && tool === "terminal"} onConnect={onConnect} />
    </div>
  );
}

// The files: the panel once connected; transfers stay on show while the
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

  // Fresh listing whenever they're opened on a live view.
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
        <div className="empty">
          {mayUseFiles(machine)
            ? "This machine doesn't allow file transfer. Its owner can turn it on in its config."
            : "You may not use files on this machine."}
        </div>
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
        <div className="empty">
          {mayOpenTerminals(machine)
            ? "This machine doesn't allow shells. Its owner can turn them on in its config."
            : "You may not open terminals on this machine."}
        </div>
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
