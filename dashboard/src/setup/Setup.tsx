// hawk-setup's window (setup/src/gui.rs): installs the
// agent or the desktop app, and updates or removes what's there. Every
// action is a command in gui.rs, the same code the command line runs; its
// progress arrives as "progress" events, one line at a time.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { type FormEvent, type JSX, type ReactNode, useCallback, useEffect, useRef, useState } from "react";

import { Alert, ConfirmButton, Corners, Dot, Logo, Segmented, type Tone, errorMessage } from "../ui.js";

interface ServiceStatus {
  state: string;
  detail: string;
  version: string;
}

interface Status {
  setup_version: string;
  agent: {
    installed: boolean;
    version: string | null;
    service: string | null;
    status: ServiceStatus | null;
    relay: string | null;
    update_policy: string | null;
    files: boolean;
    shell: boolean;
    loosen: string;
    access: string;
  };
  status_text: string | null;
  app: string | null;
  feed_configured: boolean;
  waiting: Waiting[];
  setup_files: { usable: SetupFile[]; expired: boolean };
}

// What's new in the PC's fleet and doesn't count yet (setup/src/waiting.rs).
interface Waiting {
  number: number;
  by: string;
  lines: string[];
  // Seconds until it counts; null if that's for someone here to accept.
  left: number | null;
}

interface Check {
  name: string;
  ok: boolean;
  warning: boolean;
  detail: string;
}

// What the dashboard saved under Add machine (setup/src/setup_file.rs).
interface SetupFile {
  relay: string;
  pin: string | null;
  code: string;
  expires_at: number;
}

type LineKind = "step" | "detail" | "ok" | "warn";

interface Line {
  kind: LineKind;
  text: string;
}

type Policy = "notify" | "auto" | "off";

type Screen =
  | { kind: "home" }
  | { kind: "agent"; from: SetupFile | null }
  | { kind: "working"; title: string }
  | { kind: "done"; title: string; ok: boolean; message: string };

const POLICIES: [Policy, string][] = [
  ["notify", "Ask me"],
  ["auto", "Automatic"],
  ["off", "Never"],
];

const POLICY_HINT: Record<Policy, string> = {
  notify: "New releases show in your dashboard; they install when you say so.",
  auto: "New releases install by themselves, checked against the release signature first.",
  off: "This PC never looks for updates. Run hawk-setup again to update it.",
};

// As the config has them (agent_config.rs).
type Loosen = "machine" | "wait" | "auto";
type NewAccess = "auto" | "wait" | "accept";

const LOOSEN: [Loosen, string][] = [
  ["machine", "Never"],
  ["wait", "After a wait"],
  ["auto", "At once"],
];

const LOOSEN_HINT: Record<Loosen, string> = {
  machine: "Only from this PC: open this setup again to change them. Turning them off always works from the dashboard.",
  wait: "By this PC's fleet, and a day later: those who could stop it are told at once.",
  auto: "From the dashboard and this PC's fleet, by those who may. Anyone who gets into such an account can too.",
};

const ACCESS: [NewAccess, string][] = [
  ["auto", "At once"],
  ["wait", "After a wait"],
  ["accept", "Once accepted"],
];

const ACCESS_HINT: Record<NewAccess, string> = {
  auto: "Whoever is given access to this PC later, or more of it, has it right away.",
  wait: "Whoever is given access to this PC later, or more of it, has it a day later: those who could stop it are told at once.",
  accept: "Whoever is given access to this PC later, or more of it, has it once you accept it in this setup.",
};

const inHowLong = (seconds: number): string =>
  seconds < 3600 ? "within the hour" : seconds < 5400 ? "in an hour" : `in ${Math.round(seconds / 3600)} hours`;

// The relay address from a socket URL, as people type it.
function relayFromUrl(url: string | null): string {
  if (url === null) return "";
  return url.replace(/^wss:\/\//, "").replace(/\/v1\/ws$/, "");
}

export function Setup(): JSX.Element {
  const [status, setStatus] = useState<Status | null>(null);
  const [screen, setScreen] = useState<Screen>({ kind: "home" });
  const [lines, setLines] = useState<Line[]>([]);
  const [loadError, setLoadError] = useState<string | null>(null);

  const refresh = useCallback((): void => {
    invoke<Status>("status").then(setStatus, (caught: unknown) => setLoadError(errorMessage(caught)));
  }, []);

  useEffect(refresh, [refresh]);

  useEffect(() => {
    const unlisten = listen<Line>("progress", (event) => setLines((previous) => [...previous, event.payload]));
    return () => void unlisten.then((stop) => stop());
  }, []);

  // Runs one long command, showing its progress, then its outcome.
  const work = async (title: string, command: Promise<unknown>, success: string): Promise<void> => {
    setLines([]);
    setScreen({ kind: "working", title });
    try {
      await command;
      setScreen({ kind: "done", title, ok: true, message: success });
    } catch (caught) {
      setScreen({ kind: "done", title, ok: false, message: errorMessage(caught, "something went wrong") });
    }
    refresh();
  };

  let body: ReactNode;
  if (loadError !== null) {
    body = (
      <Panel title="Setup">
        <Alert>{loadError}</Alert>
      </Panel>
    );
  } else if (status === null) {
    body = (
      <Panel title="Setup">
        <p className="muted">Looking at this PC…</p>
      </Panel>
    );
  } else if (screen.kind === "agent") {
    body = (
      <MachineForm
        status={status}
        from={screen.from}
        onCancel={() => setScreen({ kind: "home" })}
        onInstall={(form) =>
          void work(
            status.agent.installed ? "Updating the setup" : "Setting up this PC",
            invoke("install_agent", { form }),
            form.code === ""
              ? "The agent is installed and running."
              : "This PC is enrolled. Open your dashboard and check the machine's key there.",
          )
        }
      />
    );
  } else if (screen.kind === "working" || screen.kind === "done") {
    body = (
      <Panel title={screen.title} wide>
        <ProgressLog lines={lines} />
        {screen.kind === "working" ? (
          <p className="muted setup-busy">Working… keep this window open.</p>
        ) : (
          <>
            {screen.ok ? <Alert ok>{screen.message}</Alert> : <Alert>{screen.message}</Alert>}
            <div className="setup-actions">
              <button type="button" className="btn" onClick={() => setScreen({ kind: "home" })}>
                Back
              </button>
              <button type="button" className="btn btn-primary" onClick={() => void getCurrentWindow().close()}>
                Close
              </button>
            </div>
          </>
        )}
      </Panel>
    );
  } else {
    body = <Home status={status} onChange={refresh} onSetUp={(from) => setScreen({ kind: "agent", from })} work={work} />;
  }

  return (
    <main className="auth setup">
      <div className="auth-hero">
        <Logo size={220} />
        <div className="auth-wordmark">
          <span className="brand-name">HAWK</span>
          <span className="mono faint">setup {status?.setup_version ?? ""}</span>
        </div>
      </div>
      <div className="auth-side">{body}</div>
    </main>
  );
}

function Panel({ title, wide = false, children }: { title: string; wide?: boolean; children: ReactNode }): JSX.Element {
  return (
    <div className={wide ? "auth-panel setup-panel wide" : "auth-panel setup-panel"}>
      <Corners />
      <h1>{title}</h1>
      {children}
    </div>
  );
}

function Home({
  status,
  onSetUp,
  onChange,
  work,
}: {
  status: Status;
  onChange: () => void;
  onSetUp: (from: SetupFile | null) => void;
  work: (title: string, command: Promise<unknown>, success: string) => Promise<void>;
}): JSX.Element {
  const { agent, setup_files: files } = status;
  const [available, setAvailable] = useState<string | null | undefined>(undefined);
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [keepData, setKeepData] = useState(false);

  const check = (): void => {
    setChecking(true);
    setCheckError(null);
    invoke<string | null>("check_update").then(
      (version) => {
        setAvailable(version);
        setChecking(false);
      },
      (caught: unknown) => {
        setCheckError(errorMessage(caught));
        setChecking(false);
      },
    );
  };

  const linked = agent.status?.state === "connected" || agent.status?.state === "enrolled";
  const tone: Tone = agent.service !== "running" ? "err" : linked ? "ok" : "warn";

  return (
    <Panel title={agent.installed ? "This PC" : "Set up Hawk"}>
      {!status.feed_configured && (
        <Alert>This is a development build: it has no release feed to install from.</Alert>
      )}
      {agent.installed ? (
        <>
          <dl className="setup-facts">
            <dt>Version</dt>
            <dd className="mono">{agent.version ?? "unknown"}</dd>
            <dt>Service</dt>
            <dd>
              <Dot tone={tone} /> {status.status_text ?? agent.service ?? "not registered"}
            </dd>
            <dt>Relay</dt>
            <dd className="mono truncate">{relayFromUrl(agent.relay) || "not set"}</dd>
            <dt>Updates</dt>
            <dd>{POLICIES.find(([id]) => id === agent.update_policy)?.[1] ?? "Ask me"}</dd>
          </dl>
          {status.waiting.length > 0 && <Waits waiting={status.waiting} onAccepted={onChange} />}
          {available === undefined ? (
            <button type="button" className="btn btn-block" disabled={checking} onClick={check}>
              {checking ? "Checking…" : "Check for updates"}
            </button>
          ) : available === null ? (
            <Alert ok>Up to date.</Alert>
          ) : (
            <button
              type="button"
              className="btn btn-accent btn-block"
              onClick={() => void work(`Updating to ${available}`, invoke("update_agent"), `Updated to ${available}.`)}
            >
              Update to {available}
            </button>
          )}
          {checkError !== null && <Alert>{checkError}</Alert>}
          <button type="button" className="btn btn-block" onClick={() => onSetUp(null)}>
            Change relay, features or enroll again
          </button>
          <div className="setup-remove">
            <label className="check">
              <input type="checkbox" checked={keepData} onChange={(e) => setKeepData(e.target.checked)} />
              Keep settings and the machine key
            </label>
            <ConfirmButton
              small
              confirmLabel="Remove the agent"
              onConfirm={() =>
                void work(
                  "Uninstalling",
                  invoke("uninstall_agent", { keepData }),
                  keepData
                    ? "Removed. Settings and the machine key were kept for a reinstall."
                    : "Removed. Remove the machine in your dashboard too.",
                )
              }
            >
              Uninstall
            </ConfirmButton>
          </div>
        </>
      ) : (
        <>
          {files.usable.length === 0 ? (
            <>
              <p className="prose">
                Make this PC reachable from your relay. In your dashboard, under{" "}
                <span className="mono">Machines → Add machine</span>, save the setup file next to this program and open
                it again, or copy the values shown there.
              </p>
              {files.expired && (
                <Alert>The setup file next to this program has expired. Make a new one in your dashboard.</Alert>
              )}
            </>
          ) : (
            <>
              <p className="prose">
                {files.usable.length === 1
                  ? "There's a setup file from a dashboard next to this program. Use it only if you know its relay: "
                  : "There are setup files for several relays next to this program. Use one only if you know its relay: "}
                <strong>whoever made the file will be able to see and control this PC.</strong>
              </p>
              {files.usable.map((file) => (
                <button
                  key={`${file.relay} ${file.pin ?? ""}`}
                  type="button"
                  className="btn btn-primary btn-block"
                  onClick={() => onSetUp(file)}
                >
                  Set up with <span className="mono setup-relay">{file.relay}</span>
                </button>
              ))}
            </>
          )}
          <button
            type="button"
            className={files.usable.length === 0 ? "btn btn-primary btn-block" : "btn btn-block"}
            onClick={() => onSetUp(null)}
          >
            {files.usable.length === 0 ? "Set up this PC" : "Enter the values myself"}
          </button>
        </>
      )}
      <p className="auth-foot">
        {status.app === null ? (
          <>
            Want to <em>view</em> other machines from here?{" "}
            <button
              type="button"
              className="link"
              onClick={() =>
                void work(
                  "Installing the desktop app",
                  invoke("install_app"),
                  "Installed. Start Hawk from the Start menu.",
                )
              }
            >
              Install the desktop app
            </button>
            .
          </>
        ) : (
          <>Desktop app {status.app} is installed; it updates itself.</>
        )}
      </p>
    </Panel>
  );
}

// People given access here, and what else lets people do more, that doesn't
// count yet.
function Waits({ waiting, onAccepted }: { waiting: Waiting[]; onAccepted: () => void }): JSX.Element {
  const [accepted, setAccepted] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const left = waiting.filter(({ number }) => number > accepted);
  const last = left.at(-1);

  const accept = (number: number): void => {
    setError(null);
    invoke("accept", { number }).then(
      () => {
        setAccepted(number);
        // The agent takes it in within a second.
        window.setTimeout(onAccepted, 2000);
      },
      (caught: unknown) => setError(errorMessage(caught)),
    );
  };

  if (last === undefined) return <Alert ok>Accepted.</Alert>;
  return (
    <div className="setup-waits" role="region" aria-label="Waiting">
      <span className="label">New here, and waiting</span>
      <ul>
        {left.map(({ number, by, lines, left: seconds }) => (
          <li key={number}>
            {lines.map((line) => (
              <span key={line}>{line}</span>
            ))}
            <span className="field-hint">
              From {by}. {seconds === null ? "It waits until you accept it." : `It counts ${inHowLong(seconds)}.`}
            </span>
          </li>
        ))}
      </ul>
      {error !== null && <Alert>{error}</Alert>}
      <button type="button" className="btn btn-block" onClick={() => accept(last.number)}>
        {left.length === 1 ? "Accept it" : "Accept all of it"}
      </button>
      <span className="field-hint">If you didn't expect it, take it back in your dashboard.</span>
    </div>
  );
}

interface Form {
  relay: string;
  pin: string;
  code: string;
  policy: Policy;
  files: boolean;
  shell: boolean;
  loosen: Loosen;
  access: NewAccess;
}

function MachineForm({
  status,
  from,
  onCancel,
  onInstall,
}: {
  status: Status;
  from: SetupFile | null;
  onCancel: () => void;
  onInstall: (form: Form) => void;
}): JSX.Element {
  const [form, setForm] = useState<Form>({
    relay: from?.relay ?? relayFromUrl(status.agent.relay),
    pin: from?.pin ?? "",
    code: from?.code ?? "",
    policy: (status.agent.update_policy as Policy | null) ?? "notify",
    // What the config says now: off on a new machine.
    files: status.agent.files,
    shell: status.agent.shell,
    loosen: (status.agent.loosen || "machine") as Loosen,
    access: (status.agent.access || "auto") as NewAccess,
  });
  const [checks, setChecks] = useState<Check[] | null>(null);
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const set = (patch: Partial<Form>): void => {
    setForm((previous) => ({ ...previous, ...patch }));
    if (patch.relay !== undefined || patch.pin !== undefined) setChecks(null);
  };

  const check = (event: FormEvent): void => {
    event.preventDefault();
    setChecking(true);
    setError(null);
    invoke<Check[]>("preflight", { relay: form.relay, pins: form.pin.split(/[\s,]+/) }).then(
      (result) => {
        setChecks(result);
        setChecking(false);
      },
      (caught: unknown) => {
        setError(errorMessage(caught));
        setChecking(false);
      },
    );
  };

  const ready = checks !== null && checks.every((item) => item.ok);

  return (
    <form className="auth-panel setup-panel" onSubmit={check}>
      <Corners />
      <h1>{status.agent.installed ? "Relay, features and enrollment" : "Set up this PC"}</h1>
      <label className="field">
        <span className="label">Relay address</span>
        <input
          className="input"
          placeholder="relay.example.com"
          spellCheck={false}
          value={form.relay}
          onChange={(e) => set({ relay: e.target.value })}
          required
          autoFocus
        />
      </label>
      <label className="field">
        <span className="label">Relay key pin</span>
        <input
          className="input"
          placeholder="44 characters ending in ="
          spellCheck={false}
          value={form.pin}
          onChange={(e) => set({ pin: e.target.value })}
        />
      </label>
      <label className="field">
        <span className="label">Enrollment code</span>
        <input
          className="input"
          placeholder={status.agent.installed ? "only to enroll again" : "XXXXX-XXXXX-XXXXX-XXXXX-XXXXX"}
          spellCheck={false}
          value={form.code}
          onChange={(e) => set({ code: e.target.value.toUpperCase() })}
          required={!status.agent.installed}
        />
      </label>
      <div className="field">
        <span className="label">Updates</span>
        <Segmented label="Updates" options={POLICIES} value={form.policy} onChange={(policy) => set({ policy })} />
        <span className="field-hint">{POLICY_HINT[form.policy]}</span>
      </div>
      <div className="field">
        <span className="label">Features</span>
        <label className="check">
          <input type="checkbox" checked={form.files} onChange={(e) => set({ files: e.target.checked })} />
          File transfer
        </label>
        <span className="field-hint">Sending files to and from one folder (Downloads\Hawk).</span>
        <label className="check">
          <input type="checkbox" checked={form.shell} onChange={(e) => set({ shell: e.target.checked })} />
          Shell
        </label>
        <span className="field-hint">Terminals and scripts, for those you let have them.</span>
      </div>
      <div className="field">
        <span className="label">Turning these on from afar</span>
        <Segmented label="Turning these on from afar" options={LOOSEN} value={form.loosen} onChange={(loosen) => set({ loosen })} />
        <span className="field-hint">{LOOSEN_HINT[form.loosen]}</span>
      </div>
      <div className="field">
        <span className="label">New access counts</span>
        <Segmented label="New access counts" options={ACCESS} value={form.access} onChange={(access) => set({ access })} />
        <span className="field-hint">{ACCESS_HINT[form.access]}</span>
      </div>
      {checks !== null && (
        <ul className="setup-checks">
          {checks.map((item) => (
            <li key={item.name}>
              <Dot tone={!item.ok ? "err" : item.warning ? "warn" : "ok"} />
              <span className="setup-check-name">{item.name}</span>
              <span className="setup-check-detail">{item.detail}</span>
            </li>
          ))}
        </ul>
      )}
      {error !== null && <Alert>{error}</Alert>}
      <div className="setup-actions">
        <button type="button" className="btn btn-ghost" onClick={onCancel}>
          Back
        </button>
        {ready ? (
          <button type="button" className="btn btn-primary" onClick={() => onInstall(form)}>
            {status.agent.installed ? "Apply" : "Install"}
          </button>
        ) : (
          <button type="submit" className="btn btn-primary" disabled={checking}>
            {checking ? "Checking…" : "Check"}
          </button>
        )}
      </div>
    </form>
  );
}

const MARK: Record<LineKind, string> = { step: "›", detail: " ", ok: "✓", warn: "!" };

function ProgressLog({ lines }: { lines: Line[] }): JSX.Element {
  const end = useRef<HTMLDivElement | null>(null);
  // Braces: newer browsers return a Promise from scrollIntoView, and React
  // would call whatever an effect returns as its cleanup.
  useEffect(() => {
    end.current?.scrollIntoView({ block: "end" });
  }, [lines]);
  return (
    <div className="setup-log" role="log" aria-live="polite">
      {lines.map((line, index) => (
        <div key={index} className={`setup-line ${line.kind}`}>
          <span className="setup-mark">{MARK[line.kind]}</span>
          <span>{line.text}</span>
        </div>
      ))}
      <div ref={end} />
    </div>
  );
}
