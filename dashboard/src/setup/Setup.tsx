// hawk-setup's window (setup/src/gui.rs): installs the
// agent or the app, and updates or removes what's there. Every
// action is a command in gui.rs, the same code the command line runs; its
// progress arrives as "progress" events, one line at a time.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Fragment, type FormEvent, type JSX, type ReactNode, useCallback, useEffect, useRef, useState } from "react";

import { ProfilePicker } from "../pages/ProfilePicker.js";
import { CHOICES, type Said, looser, nameOf, profileNamed, profileOf, settingsOf, stricter } from "../recommended.js";
import { Alert, ConfirmButton, Corners, Dot, Logo, Segmented, Tag, type Tone, errorMessage } from "../ui.js";
import { type ByFleet, asShown, counting, withFleets } from "./byFleet.js";
import { type Waiting, told } from "./waits.js";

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
    // By the names the config has (recommended.ts).
    settings: Said;
    by_fleet: Record<string, ByFleet>;
  };
  status_text: string | null;
  app: string | null;
  feed_configured: boolean;
  waiting: Waiting[];
  setup_files: { usable: SetupFile[]; expired: boolean };
}

// What's new in the PC's fleet and doesn't count yet (setup/src/waiting.rs).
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
  many: boolean;
  // What a new PC allows, by the names the config has.
  settings: Said;
}

type LineKind = "step" | "detail" | "ok" | "warn";

interface Line {
  kind: LineKind;
  text: string;
}

type Screen =
  | { kind: "home" }
  | { kind: "agent"; from: SetupFile | null }
  | { kind: "working"; title: string }
  | { kind: "done"; title: string; ok: boolean; message: string };

// What each is about; what a looser one opens is said beside it.
const HINTS: Record<string, string> = {
  "shell.enabled": "For those you let have them, as this PC's signed-in user or another account.",
  "shell.system": "With full control of this PC.",
  "files.enabled": "To and from one folder: Hawk, in Downloads.",
  "displays.shareable": "Which can be watched.",
  "clipboard.mode": "Whether what's copied here can be read by whoever is connected.",
  "update.policy": "Only releases signed by Hawk install. With “Never” this PC doesn't look: run hawk-setup again to update it.",
  "remote.loosen": "Turning them off always works from the dashboard. “After a wait” is by this PC's fleet, and a day later.",
  "remote.access": "For whoever is given access to this PC later, or more of it. Those who could stop it are told at once.",
};

// The strictest first, as setup starts from there.
const optionsOf = (key: string): [string, string][] => {
  const values = CHOICES.find((choice) => choice.key === key)!.values.map(([value, name]): [string, string] => [value, name]);
  return [...(key === "update.policy" ? [["off", "Never"] as [string, string]] : []), ...values.reverse()];
};

const LOOK_AGAIN_MS = 5000;

const nameIn = (key: string, value: string): string => optionsOf(key).find(([one]) => one === value)?.[1] ?? value;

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

  // Again while it's on the first page: what waits here may come meanwhile.
  const home = screen.kind === "home";
  useEffect(() => {
    refresh();
    if (!home) return;
    const timer = window.setInterval(refresh, LOOK_AGAIN_MS);
    return () => window.clearInterval(timer);
  }, [refresh, home]);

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
              : form.code.startsWith("hawk-key-")
                ? "This PC is in the fleet, and running."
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

  const more = looser(withFleets(agent.settings, agent.by_fleet), {});
  const byFleet = counting(agent.settings, agent.by_fleet);
  const fleetsOf = [...new Set(more.flatMap(({ key }) => byFleet[key]?.by ?? []))];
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
            <dd>{nameIn("update.policy", agent.settings["update.policy"] ?? "notify")}</dd>
            <dt>Allows</dt>
            <dd>
              {more.length === 0
                ? "No more than recommended"
                : `More than recommended: ${more.map(({ label }) => label.toLowerCase()).join(", ")}`}
              {fleetsOf.length > 0 && `. Some of it is set by ${fleetsOf.join(" and ")}`}
            </dd>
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
                  key={`${file.relay} ${file.pin ?? ""} ${file.many}`}
                  type="button"
                  className="btn btn-primary btn-block"
                  onClick={() => onSetUp(file)}
                >
                  Set up with <span className="mono setup-relay">{file.relay}</span>
                  {file.many && files.usable.some((other) => other.relay === file.relay && !other.many) && " (for many)"}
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
                  "Installing the app",
                  invoke("install_app"),
                  "Installed. Start Hawk from the Start menu.",
                )
              }
            >
              Install Hawk's app
            </button>
            .
          </>
        ) : (
          <>Hawk's app {status.app} is installed; it updates itself.</>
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
        {left.map(({ number, by, people, settings, left: seconds }) => (
          <li key={number}>
            {told({ people, settings }).map(({ text, detail }) => (
              <Fragment key={text}>
                <span>{text}</span>
                {detail !== null && <span className="field-hint">{detail}</span>}
              </Fragment>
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
  settings: Record<string, string>;
}

// The relay and the code; what the PC is for, to take as it is; every
// setting; and what's looser than recommended, before anything is installed.
type Step = "relay" | "profile" | "choose" | "last";

// In place of a profile: as the setup file says.
const FILE = "file";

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
    settings: { ...status.agent.settings },
  });
  const [step, setStep] = useState<Step>("relay");
  // By the relay, on top of Hawk's.
  const [byRelay, setByRelay] = useState<Said>({});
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
    const all = Promise.all([
      invoke<Check[]>("preflight", { relay: form.relay, pins: form.pin.split(/[\s,]+/) }),
      invoke<Said>("recommended", { relay: form.relay }).catch((): Said => ({})),
    ]);
    all.then(
      ([result, said]) => {
        setChecks(result);
        setByRelay(stricter(said));
        setChecking(false);
      },
      (caught: unknown) => {
        setError(errorMessage(caught));
        setChecking(false);
      },
    );
  };

  const { installed } = status.agent;
  const byFile = from?.settings ?? {};
  const hasFile = Object.keys(byFile).length > 0;
  const ready = checks !== null && checks.every((item) => item.ok);
  // The fleet's count, whatever is picked here.
  const byFleet = counting(form.settings, status.agent.by_fleet);
  const now = withFleets(form.settings, status.agent.by_fleet);
  const more = looser(now, byRelay);
  const [picked, setPicked] = useState(hasFile ? FILE : "recommended");

  if (step === "profile") {
    const asFile = picked === FILE;
    const settings = { ...settingsOf(profileNamed(asFile ? "recommended" : picked)!, byRelay), ...(asFile && byFile) };
    return (
      <Panel title="What this PC allows">
        <p className="prose">
          What is this PC for? {hasFile ? "Whoever's fleet it goes in can see and control it" : "You can see and control it"}{" "}
          either way, and it can all be changed later, at this PC.
        </p>
        <div className="field">
          <ProfilePicker
            value={picked}
            more={hasFile ? [[FILE, "Setup file"]] : []}
            none="What the setup file says, and otherwise what Hawk recommends."
            onPick={(_, name) => setPicked(name)}
          />
        </div>
        <dl className="setup-facts wide">
          {CHOICES.filter(({ key }) => key !== "shell.system").map(({ key, label }) => (
            <Fact key={key} label={label}>
              {nameOf(key, settings[key] ?? "")} {asFile && byFile[key] !== undefined ? (
                <Tag title="The setup file says so">Setup file</Tag>
              ) : (
                byRelay[key] !== undefined && settings[key] === byRelay[key] && <Tag title="This relay recommends it">Your relay</Tag>
              )}
            </Fact>
          ))}
        </dl>
        <div className="setup-actions">
          <button type="button" className="btn btn-ghost" onClick={() => setStep("relay")}>
            Back
          </button>
          <button
            type="button"
            className="btn"
            onClick={() => {
              set({ settings });
              setStep("choose");
            }}
          >
            Choose myself
          </button>
          {looser(settings, byRelay).length === 0 ? (
            <button type="button" className="btn btn-primary" onClick={() => onInstall({ ...form, settings })}>
              Install
            </button>
          ) : (
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => {
                set({ settings });
                setStep("last");
              }}
            >
              Next
            </button>
          )}
        </div>
      </Panel>
    );
  }

  if (step === "choose") {
    return (
      <Panel title="What this PC allows" wide>
        <div className="field">
          <span className="label">What it's for</span>
          <ProfilePicker
            value={profileOf(form.settings, byRelay)?.name}
            onPick={(profile) => profile !== undefined && set({ settings: settingsOf(profile, byRelay) })}
          />
        </div>
        {CHOICES.filter(({ key }) => key !== "shell.system" || now["shell.enabled"] === "true").map(({ key, label }) => (
          <div key={key} className="field">
            <span className="label">{label}</span>
            <Segmented
              label={label}
              options={optionsOf(key)}
              value={now[key] ?? ""}
              disabled={byFleet[key] !== undefined}
              onChange={(value) => set({ settings: { ...form.settings, [key]: value } })}
            />
            <span className="field-hint">{HINTS[key]}</span>
            {byFleet[key] !== undefined && (
              <span className="setup-opens">
                Set by {byFleet[key].by}, and changed on the dashboard's Fleets page.
                {byFleet[key].looser && " To decide it here, pick “Never” under “Turning these on from afar”."}
              </span>
            )}
            {more
              .filter((one) => one.key === key)
              .map((one) => (
                <span key={key} className="setup-opens">
                  {one.opens}
                  {one.byRelay && ` Your relay recommends “${nameOf(key, one.recommended)}”.`}
                </span>
              ))}
          </div>
        ))}
        <div className="setup-actions">
          <button type="button" className="btn btn-ghost" onClick={() => setStep(installed ? "relay" : "profile")}>
            Back
          </button>
          <button type="button" className="btn btn-primary" onClick={() => setStep("last")}>
            Next
          </button>
        </div>
      </Panel>
    );
  }

  if (step === "last") {
    return (
      <Panel title={installed ? "Before it changes" : "Before it's installed"}>
        {more.length === 0 ? (
          <p className="prose">This PC allows no more than recommended.</p>
        ) : (
          <>
            <p className="prose">This PC will allow more than recommended:</p>
            <ul className="setup-looser" aria-label="More than recommended">
              {more.map(({ key, label, name, opens }) => (
                <li key={key}>
                  <strong>
                    {label}: {name.toLowerCase()}
                    {byFleet[key] !== undefined && `, set by ${byFleet[key].by}`}
                  </strong>
                  <span>{opens}</span>
                </li>
              ))}
            </ul>
          </>
        )}
        <div className="setup-actions">
          <button type="button" className="btn btn-ghost" onClick={() => setStep("choose")}>
            Back
          </button>
          <button
            type="button"
            className="btn btn-primary"
            onClick={() => onInstall({ ...form, settings: asShown(form.settings, status.agent.by_fleet) })}
          >
            {installed ? "Apply" : "Install"}
          </button>
        </div>
      </Panel>
    );
  }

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
          onChange={(e) => set({ code: e.target.value.startsWith("hawk-") ? e.target.value : e.target.value.toUpperCase() })}
          required={!status.agent.installed}
        />
      </label>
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
          <button type="button" className="btn btn-primary" onClick={() => setStep(installed ? "choose" : "profile")}>
            Next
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

function Fact({ label, children }: { label: string; children: ReactNode }): JSX.Element {
  return (
    <>
      <dt>{label}</dt>
      <dd>{children}</dd>
    </>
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
