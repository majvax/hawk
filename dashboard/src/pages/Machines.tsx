// The machines: all of them, one's own page, or the open one.
import { type JSX, useEffect, useRef, useState } from "react";

import { type EnrollmentCode, formatTime, getRecommended } from "../api.js";
import { useAlerts } from "../analytics/useAlerts.js";
import { lost, lostText } from "../lostMachines.js";
import type { Machine } from "../protocol.js";
import { PROFILES, type Profile, type Said, ownOf } from "../recommended.js";
import { docsUrl, relayHost } from "../relay.js";
import { createEnrollment } from "../security/e2e.js";
import type { Identity } from "../security/keys.js";
import { saveSetupFile } from "../setupFile.js";
import { Alert, CodeBlock, errorMessage, useNow } from "../ui.js";
import type { Dashboard } from "../useDashboard.js";
import { AlertToasts, AlertsDialog } from "./Alerts.js";
import { MachinePage } from "./MachinePage.js";
import { MachinesHome } from "./MachinesHome.js";
import { OperatorsSeeMachine } from "./OperatorsSee.js";
import { ProfilePicker } from "./ProfilePicker.js";
import { type Part, Session, type Tool, partsOf } from "./Session.js";

// a script or a terminal.
function installCommand(enrollment: EnrollmentCode, profile: Profile, program = "hawk-setup install agent"): string {
  const pin = enrollment.relayPin === null ? "" : ` --pin ${enrollment.relayPin}`;
  const is = profile === PROFILES[0] ? "" : ` --profile ${profile.name}`;
  return `${program} --relay ${relayHost()}${pin} --code ${enrollment.code}${is}`;
}

export function MachinesPage({
  dashboard,
  identity,
  visible,
  onWhole,
  onFleets,
}: {
  dashboard: Dashboard;
  identity: Identity;
  visible: boolean;
  // Whether an open machine has the window to itself.
  onWhole: (whole: boolean) => void;
  onFleets: () => void;
}): JSX.Element {
  const { machines, sessionId, screenShown, startView, stopView } = dashboard;
  const [selectedId, setSelectedId] = useState<string | null>(null);
  // On the open machine, rather than on the pages; it goes on behind them.
  const [inside, setInside] = useState(false);
  const [tool, setTool] = useState<Tool | null>(null);
  const [enrollment, setEnrollment] = useState<EnrollmentCode | null>(null);
  const [error, setError] = useState<string | null>(null);
  // The machine whose alert thresholds are being set.
  const [alertsFor, setAlertsFor] = useState<Machine | null>(null);
  const alerts = useAlerts(dashboard);
  const now = useNow();

  const open = machines.find((machine) => machine.id === sessionId) ?? null;
  const onOpenOne = inside && open !== null;
  const selected = machines.find((machine) => machine.id === selectedId) ?? null;
  useEffect(() => onWhole(onOpenOne), [onWhole, onOpenOne]);

  // Its view closes and its page goes away: why is said in their place.
  const [gone, setGone] = useState<Machine | null>(null);
  const used = useRef<Machine[]>([]);
  useEffect(() => {
    const was = lost(used.current, machines);
    // Or it's back.
    setGone((before) => was ?? (machines.some(({ id }) => id === before?.id) ? null : before));
    used.current = [open, selected].filter((machine) => machine !== null);
  }, [machines, open, selected]);

  const select = (id: string | null): void => {
    setGone(null);
    setSelectedId(id);
    setInside(false);
  };

  // With no part named, what it's opened for first; or, if it's open, as it was.
  const enter = (machine: Machine, part?: Part): void => {
    setGone(null);
    setSelectedId(machine.id);
    setInside(true);
    const isOpen = machine.id === sessionId;
    if (isOpen && part === undefined) return;
    const wanted = part ?? partsOf(machine)[0] ?? "screen";
    if (wanted !== "screen") setTool(wanted);
    else if (!isOpen) setTool(null);
    startView(machine.id, wanted === "screen" || (isOpen && screenShown) ? "screen" : "tools");
  };

  const addMachine = async (): Promise<void> => {
    setError(null);
    try {
      setEnrollment(await createEnrollment(identity));
      select(null);
    } catch (caught) {
      setError(errorMessage(caught));
    }
  };

  return (
    <div className="machines">
      <section className="pane" aria-label={selected?.name ?? "Machines"} hidden={onOpenOne}>
        {error !== null && (
          <div style={{ padding: "14px 14px 0" }}>
            <Alert>{error}</Alert>
          </div>
        )}
        {gone !== null && (
          <div className="banner" role="alert">
            <span>{lostText(gone.name)}</span>
            <button type="button" className="btn btn-sm" onClick={() => select(null)}>
              OK
            </button>
          </div>
        )}
        {enrollment !== null && selected === null && (
          <Enrollment
            enrollment={enrollment}
            onMany={() => {
              setEnrollment(null);
              onFleets();
            }}
            onDone={() => setEnrollment(null)}
          />
        )}
        {selected === null ? (
          <MachinesHome
            dashboard={dashboard}
            identity={identity}
            alerts={alerts}
            now={now}
            visible={visible && !onOpenOne}
            onSelect={select}
            onConnect={(machine) => enter(machine)}
            onTerminal={(machine) => enter(machine, "terminal")}
            onReturn={() => open !== null && enter(open)}
            onAdd={() => void addMachine()}
          />
        ) : (
          <MachinePage
            key={selected.id}
            dashboard={dashboard}
            machine={selected}
            identity={identity}
            alerts={alerts}
            now={now}
            visible={visible && !onOpenOne}
            onOpen={(part) => enter(selected, part)}
            onHome={() => select(null)}
            onLocalAlerts={() => setAlertsFor(selected)}
          />
        )}
      </section>

      {/* Always mounted: it keeps the picture and the terminals' scrollback
          while a page is on show. */}
      <Session
        dashboard={dashboard}
        machine={open}
        tool={tool}
        shown={visible && onOpenOne}
        onTool={setTool}
        onPage={() => setInside(false)}
        onEnd={stopView}
        onConnect={(machine) => enter(machine)}
      />

      {alertsFor !== null && <AlertsDialog machine={alertsFor} alerts={alerts} onClose={() => setAlertsFor(null)} />}
      <AlertToasts toasts={alerts.toasts} onDismiss={alerts.dismissToast} onOpen={select} />
    </div>
  );
}

export function Enrollment({
  enrollment,
  into,
  onMany,
  onDone,
}: {
  enrollment: EnrollmentCode;
  // To where one file for many machines is made.
  onMany?: () => void;
  // The fleet it goes in, by name.
  into?: string;
  onDone: () => void;
}): JSX.Element {
  const [profile, setProfile] = useState<Profile>(PROFILES[0]!);
  const [byRelay, setByRelay] = useState<Said>({});
  useEffect(() => {
    getRecommended().then(setByRelay, () => {});
  }, []);
  return (
    <div className="enroll" role="region" aria-label="Add a machine">
      <div className="block-head">
        <h2 style={{ flex: 1 }}>Add a machine{into !== undefined && ` to ${into}`}</h2>
        <a className="btn btn-ghost btn-sm" href={docsUrl("/docs/machine")} target="_blank" rel="noopener">
          Setup guide
        </a>
        <button type="button" className="btn btn-sm" onClick={onDone}>
          Done
        </button>
      </div>
      {onMany !== undefined && (
        <p className="field-hint">
          Adding many? One setup file does for all of them:{" "}
          <button type="button" className="link" onClick={onMany}>
            make it under Fleets
          </button>
          .
        </p>
      )}
      <ol className="steps">
        <li>
          <span>
            Enrollment code. It works once and expires at{" "}
            <span className="num">{formatTime(enrollment.expiresAt)}</span>. It won't be shown again.
          </span>
          <CodeBlock value={enrollment.code} big />
        </li>
        <li>
          <span>
            What the machine is for. It fills in what it allows from the start, in the file and the commands below. Someone at
            the machine can change all of it.
          </span>
          <ProfilePicker value={profile.name} onPick={(next) => next !== undefined && setProfile(next)} />
        </li>
        <li>
          <span>
            On the PC, put this file in the same folder as <span className="mono">hawk-setup.exe</span> from the
            release, and run it: the values below are filled in. Until the code is used or expires, whoever has the
            file can add a machine to your fleet.
          </span>
          <button type="button" className="btn btn-primary" onClick={() => saveSetupFile(enrollment, relayHost(), ownOf(profile, byRelay))}>
            Save the setup file
          </button>
          <span className="field-hint">
            Or enter them yourself. The code never reaches the relay: it lets your machine and this browser check each
            other's keys.
          </span>
          <dl className="enroll-values">
            <dt>Relay</dt>
            <dd>
              <CodeBlock value={relayHost()} />
            </dd>
            {enrollment.relayPin !== null && (
              <>
                <dt>Key pin</dt>
                <dd>
                  <CodeBlock value={enrollment.relayPin} />
                </dd>
              </>
            )}
          </dl>
          <span className="field-hint">
            Or from an elevated terminal, for a script or a PC without a screen:
          </span>
          <CodeBlock value={installCommand(enrollment, profile)} />
          <span className="field-hint">
            On Linux, in the folder with <code>hawk-setup</code>:
          </span>
          <CodeBlock value={installCommand(enrollment, profile, "sudo ./hawk-setup install agent")} />
          {enrollment.relayPin !== null && (
            <span className="field-hint">
              The pin makes the machine accept only this relay's TLS key, even from a certificate it would otherwise
              trust.
            </span>
          )}
        </li>
        <li>
          <span>
            The machine shows up in the list once it connects. This browser then checks its key against the code
            and adds it to the fleet, which can take a fresh second factor: its page asks for one. Made the
            code elsewhere? Compare fingerprints there instead.
          </span>
          <span />
        </li>
      </ol>
      <OperatorsSeeMachine />
    </div>
  );
}
