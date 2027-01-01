// A machine's settings: the few that matter first, in plain words and marked
// with who decides them, and the rest under Advanced, as its config file has
// them. The machine describes each and checks every change itself.
import { type FormEvent, type JSX, type ReactNode, useCallback, useEffect, useRef, useState } from "react";

import { type OfflineRule, rulesText } from "../analytics/machineAlerts.js";
import { getOfflineAlert, getRecommended, renameMachine } from "../api.js";
import {
  type ConfigSetting,
  type ConfigState,
  type SettingValue,
  changesFrom,
  checkValue,
  formatValue,
  groupByTable,
  isFixed,
  isOneWay,
  settingName,
} from "../machineConfig.js";
import { whileRemoving } from "../lostMachines.js";
import { may } from "../permissions.js";
import {
  ALLOWS,
  DECIDES,
  type Draft,
  type PlainSetting,
  UPDATES,
  advancedOf,
  decidedBy,
  filled,
  fromText,
  optionsOf,
  profileIn,
  shownOf,
  valueIn,
  warningOf,
} from "../plainSettings.js";
import { type Machine, hasFeature } from "../protocol.js";
import { type Profile, type Said, profileNamed } from "../recommended.js";
import type { Identity } from "../security/keys.js";
import { removeMachine } from "../security/lists.js";
import { useStepUp } from "../security/stepUp.js";
import { Alert, ConfirmButton, Segmented, Tag, errorMessage } from "../ui.js";
import type { Dashboard } from "../useDashboard.js";
import { ANSWER_TIMEOUT_MS, NotConnected, isSecured } from "./Connection.js";
import { KeyStorage, MachineVerification, useKeyPrint } from "./MachineAccess.js";
import { MachineAlertsPanel } from "./MachineAlerts.js";
import { ProfilePicker } from "./ProfilePicker.js";

const seesConfig = (machine: Machine): boolean => may(machine, "config.see") && hasFeature(machine, "config");
export const seesAlerts = (machine: Machine): boolean =>
  machine.owner || (may(machine, "alerts.see") && hasFeature(machine, "metrics"));

// Whether there's anything of it to see.
export const hasSettings = (machine: Machine): boolean =>
  seesConfig(machine) || seesAlerts(machine) || may(machine, "machine.rename") || may(machine, "machines.remove");

export function MachineSettings({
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
  const [alerts, setAlerts] = useState(false);
  const form = useConfigForm(dashboard, machine);
  const secured = isSecured(dashboard, machine, dashboard.viewingId);

  if (machine.fleet === null) {
    return (
      <div className="page machine-settings">
        <MachineVerification machine={machine} identity={identity} check={dashboard.enrollmentChecks[machine.id]} />
        <Section title="This machine">
          <Remove machine={machine} identity={identity} onRemoved={onRemoved} />
        </Section>
      </div>
    );
  }
  if (alerts && seesAlerts(machine)) {
    return (
      <>
        <div className="page-line">
          <button type="button" className="crumb" onClick={() => setAlerts(false)}>
            <span aria-hidden>‹</span> Settings
          </button>
        </div>
        <MachineAlertsPanel
          machine={machine}
          metrics={dashboard.metrics}
          actions={dashboard.metricsActions}
          secured={secured}
          onHere={onLocalAlerts}
          notConnected={<NotConnected dashboard={dashboard} machine={machine} onConnect={onConnect} />}
        />
      </>
    );
  }

  const { config } = form;
  const allows = config === null ? [] : shownOf(ALLOWS, config.settings, form.draft);
  const decides = config === null ? [] : shownOf(DECIDES, config.settings, form.draft);
  const updates = config === null ? [] : shownOf(UPDATES, config.settings, form.draft);
  const rows = (some: [PlainSetting, ConfigSetting][]): JSX.Element[] =>
    some.map(([plain, setting]) => <PlainRow key={plain.key} plain={plain} setting={setting} form={form} config={config!} />);

  return (
    <form className="page machine-settings" onSubmit={form.save}>
      {seesConfig(machine) && config === null && (
        <Section title="What it allows">
          {!secured ? (
            <NotConnected dashboard={dashboard} machine={machine} onConnect={onConnect} />
          ) : machine.config !== true ? (
            <div className="empty">
              This machine's agent is too old to show its settings here. Update it, or edit config.toml on the machine.
            </div>
          ) : form.unanswered ? (
            <div className="empty tool-connect">
              <span>No answer from the machine.</span>
              <button type="button" className="btn btn-sm" onClick={form.retry}>
                Try again
              </button>
            </div>
          ) : (
            <div className="empty">Asking the machine…</div>
          )}
        </Section>
      )}
      {config !== null && config.settings.length === 0 && config.error !== "" && <Alert>{config.error}</Alert>}
      {config !== null && allows.length > 0 && config.writable && may(machine, "config.change") && (
        <Section title="What it's for" about="Fills in the settings below, to look at before you save.">
          <PickedProfile config={config} form={form} />
        </Section>
      )}
      {allows.length > 0 && (
        <Section
          title="What it allows"
          about={
            <>
              To anyone with access, whatever their share says.
              {config?.writable === false && " You can see these, not change them."}
              {config?.settings.some(({ fleet }) => fleet !== null) === true &&
                " What a fleet sets is changed on the Fleets page."}
            </>
          }
        >
          {rows(allows)}
        </Section>
      )}
      {decides.length > 0 && (
        <Section title="Changes from afar" about="With nobody at the machine. Making one of these stricter can only be undone there.">
          {rows(decides)}
        </Section>
      )}
      {seesAlerts(machine) && (
        <Section title="Alerts" about="Told whether or not a dashboard is open.">
          <AlertsRow dashboard={dashboard} machine={machine} secured={secured} onChange={() => setAlerts(true)} />
        </Section>
      )}
      {updates.length > 0 && (
        <Section
          title="Updates"
          about={
            (machine.version == null ? "" : `It has Hawk ${machine.version}. `) +
            (machine.updateAvailable == null ? "" : `${machine.updateAvailable} is out.`)
          }
        >
          {rows(updates)}
        </Section>
      )}
      <Section title="This machine">
        {may(machine, "machine.rename") && <Name machine={machine} />}
        <Key machine={machine} identity={identity} />
        {may(machine, "machines.remove") && <Remove machine={machine} identity={identity} onRemoved={onRemoved} />}
      </Section>
      {config !== null && config.settings.length > 0 && <Advanced machine={machine} config={config} form={form} />}
      {config !== null && <SaveBar config={config} form={form} />}
    </form>
  );
}

function Section({ title, about, children }: { title: string; about?: ReactNode; children: ReactNode }): JSX.Element {
  return (
    <section className="section" aria-label={title}>
      <div className="section-aside">
        <h2>{title}</h2>
        {about !== undefined && <p>{about}</p>}
      </div>
      <div className="section-main">{children}</div>
    </section>
  );
}

// What it is on the left, what's to say of it below, and its control.
function Row({
  label,
  hint,
  notes = [],
  children,
}: {
  label: ReactNode;
  hint?: ReactNode;
  notes?: (string | null)[];
  children: ReactNode;
}): JSX.Element {
  return (
    <div className="plain-row">
      <div className="plain-text">
        <span className="plain-label">{label}</span>
        {hint !== undefined && <span className="field-hint">{hint}</span>}
        {notes.map((note) => note !== null && <span key={note} className="plain-note">{note}</span>)}
      </div>
      <div className="plain-control">{children}</div>
    </div>
  );
}

// --- Its config ---------------------------------------------------------------

interface Form {
  config: ConfigState | null;
  draft: Draft;
  set: (key: string, value: SettingValue) => void;
  fill: (values: Draft) => void;
  discard: () => void;
  changes: Record<string, SettingValue>;
  invalid: boolean;
  byRelay: Said;
  // May be changed by whoever looks, and nothing is being saved.
  editable: boolean;
  pending: boolean;
  // What was last saved, until something else is changed.
  saved: { restart: boolean } | null;
  // A save, or the first load, that the machine never answered.
  timedOut: boolean;
  unanswered: boolean;
  retry: () => void;
  save: (event: FormEvent) => void;
}

// What's drafted stays while something else of the settings shows.
function useConfigForm(dashboard: Dashboard, machine: Machine): Form {
  const { config: shown, requestConfig, saveConfig, elevated, elevate } = dashboard;
  const requestStepUp = useStepUp();
  const ready = isSecured(dashboard, machine, dashboard.viewingId) && machine.config === true && seesConfig(machine);
  const config = ready ? shown : null;
  const [draft, setDraft] = useState<Record<string, SettingValue>>({});
  const [pending, setPending] = useState(false);
  // To send once the view is confirmed with a code.
  const [held, setHeld] = useState<Record<string, SettingValue> | null>(null);
  const [saved, setSaved] = useState<{ restart: boolean } | null>(null);
  // The relay drops a change without a word (a lapsed step-up, too many at
  // once), so a save the machine never answers gives up after a while.
  const [timedOut, setTimedOut] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [unanswered, setUnanswered] = useState(false);
  const [byRelay, setByRelay] = useState<Said>({});

  // Without it, Hawk's own recommendations still show.
  useEffect(() => {
    getRecommended().then(setByRelay, () => {});
  }, []);

  // Fresh whenever the settings are opened on a live view.
  useEffect(() => {
    if (ready) requestConfig();
  }, [ready, requestConfig, attempt]);
  const waiting = ready && config === null;
  useEffect(() => {
    setUnanswered(false);
    if (!waiting) return;
    const timer = window.setTimeout(() => setUnanswered(true), ANSWER_TIMEOUT_MS);
    return () => window.clearTimeout(timer);
  }, [waiting, attempt]);

  useEffect(() => {
    if (!pending) return;
    const timer = window.setTimeout(() => {
      setPending(false);
      setHeld(null);
      setTimedOut(true);
    }, ANSWER_TIMEOUT_MS);
    return () => window.clearTimeout(timer);
  }, [pending]);

  // Each answer from the machine settles the save waiting on it. A saved
  // change empties the form; a refused one keeps it, to fix and try again. The
  // machine may tell its config again right after, so it's its values that say
  // which of the two it was.
  const sent = useRef<Record<string, SettingValue>>({});
  useEffect(() => {
    setPending(false);
    setTimedOut(false);
    const mine = config?.settings.filter(({ key }) => key in sent.current) ?? [];
    if (mine.length === 0) return;
    if (mine.every(({ key, value }) => value === sent.current[key])) {
      setSaved({ restart: mine.some(({ apply }) => apply === "restart") });
      setDraft({});
    }
    sent.current = {};
  }, [config]);

  const settings = config?.settings ?? [];
  const changes = changesFrom(settings, draft);
  const invalid = settings.some((setting) => setting.key in changes && checkValue(setting, changes[setting.key]!) !== null);

  const send = useCallback(
    (what: Record<string, SettingValue>): void => {
      if (!saveConfig(what)) return setTimedOut(true);
      sent.current = what;
      setPending(true);
    },
    [saveConfig],
  );
  useEffect(() => {
    if (held === null || !elevated) return;
    setHeld(null);
    send(held);
  }, [held, elevated, send]);

  const save = (event: FormEvent): void => {
    event.preventDefault();
    if (Object.keys(changes).length === 0 || invalid || pending) return;
    setTimedOut(false);
    if (elevated) return send(changes);
    void requestStepUp().then((ok) => {
      if (!ok) return;
      setPending(true);
      setHeld(changes);
      elevate();
    });
  };

  return {
    config,
    draft,
    set: (key, value) => {
      setSaved(null);
      setDraft((current) => ({ ...current, [key]: value }));
    },
    fill: (values) => {
      setSaved(null);
      setDraft((current) => ({ ...current, ...values }));
    },
    discard: () => setDraft({}),
    changes,
    invalid,
    byRelay,
    editable: may(machine, "config.change") && config?.writable === true && !pending,
    pending,
    saved,
    timedOut,
    unanswered,
    retry: () => setAttempt((count) => count + 1),
    save,
  };
}

function PlainRow({
  plain,
  setting,
  form,
  config,
}: {
  plain: PlainSetting;
  setting: ConfigSetting;
  form: Form;
  config: ConfigState;
}): JSX.Element {
  const options = optionsOf(plain, setting);
  return (
    <Row
      label={
        <>
          {plain.label}
          {setting.key in form.changes && <Tag tone="accent">changed</Tag>}
        </>
      }
      hint={plain.hint}
      notes={[decidedBy(config.settings, setting, config.writable), warningOf(config.settings, setting, form.draft, form.byRelay)]}
    >
      <Segmented
        label={plain.label}
        options={options.map(({ value, name }) => [value, name] as const)}
        value={String(valueIn(form.draft, setting))}
        disabled={!form.editable || isFixed(setting)}
        refused={options.filter(({ refused }) => refused).map(({ value }) => value)}
        refusedWhy="Only someone at the machine can set it to this"
        onChange={(value) => form.set(setting.key, fromText(setting, value))}
      />
    </Row>
  );
}

// One that can't be had from here in full stays chosen for as long as what it
// did fill in is there, and says what it left.
function PickedProfile({ config, form }: { config: ConfigState; form: Form }): JSX.Element {
  const [picked, setPicked] = useState<string | null>(null);
  const { settings } = config;
  const fill = (profile: Profile) => filled(profile, settings, form.byRelay);
  const chosen = picked === null ? undefined : profileNamed(picked);
  const got = chosen === undefined ? undefined : fill(chosen);
  const stands =
    got !== undefined && settings.every((one) => got.draft[one.key] === undefined || got.draft[one.key] === valueIn(form.draft, one));
  const now = stands ? chosen : profileIn(settings, form.draft, form.byRelay);
  return (
    <>
      <ProfilePicker
        value={now?.name}
        disabled={!form.editable}
        onPick={(profile) => {
          if (profile === undefined) return;
          setPicked(profile.name);
          form.fill(fill(profile).draft);
        }}
      />
      {stands && got.left.length > 0 && (
        <span className="plain-note" role="status">
          These can't be changed to fit it from here: {got.left.join(", ")}. Each says below who can.
        </span>
      )}
    </>
  );
}

function SaveBar({ config, form }: { config: ConfigState; form: Form }): JSX.Element | null {
  const { changes, pending, saved, timedOut } = form;
  const count = Object.keys(changes).length;
  // Why there's nothing to show is said in its place.
  const error = timedOut ? "No answer from the machine. Try again." : config.settings.length > 0 ? config.error : "";
  if (count === 0 && saved === null && error === "") return null;
  return (
    <div className="save-bar" role="status">
      <span className={error !== "" || form.invalid ? "warn" : undefined}>
        {error !== ""
          ? error
          : saved !== null && count === 0
            ? `Saved on the machine.${saved.restart ? " What's marked “after restart” counts when its agent next starts." : ""}`
            : form.invalid
              ? "One of them can't be saved as it is."
              : `${count === 1 ? "One change" : `${count} changes`}, not saved yet.`}
      </span>
      {count > 0 && (
        <>
          <button type="button" className="btn btn-ghost" disabled={pending} onClick={form.discard}>
            Discard
          </button>
          <button type="submit" className="btn btn-primary" disabled={form.invalid || pending}>
            {pending ? "Saving…" : "Save"}
          </button>
        </>
      )}
    </div>
  );
}

// The rest of its config file, by its own names.
function Advanced({ machine, config, form }: { machine: Machine; config: ConfigState; form: Form }): JSX.Element {
  const [opened, setOpened] = useState(false);
  const settings = advancedOf(config.settings);
  // What's changed there stays in sight.
  const open = opened || settings.some(({ key }) => key in form.changes);
  return (
    <section className="advanced" aria-label="Advanced">
      <div className="advanced-head">
        <button type="button" className="btn" aria-expanded={open} onClick={() => setOpened(!open)}>
          Advanced
        </button>
        <span className="muted">{settings.length} more, as in its config file</span>
      </div>
      {open && (
        <>
          {groupByTable(settings).map(([table, some]) => (
            <div key={table} className="block">
              <span className="label">{table}</span>
              <div className="config-list">
                {some.map((setting) => (
                  <AdvancedRow key={setting.key} setting={setting} form={form} config={config} />
                ))}
              </div>
            </div>
          ))}
          <span className="field-hint">
            The machine's ID: <code className="mono">{machine.id}</code>
          </span>
        </>
      )}
    </section>
  );
}

function AdvancedRow({ setting, form, config }: { setting: ConfigSetting; form: Form; config: ConfigState }): JSX.Element {
  const value = valueIn(form.draft, setting);
  const changed = setting.key in form.changes;
  const problem = changed ? checkValue(setting, value) : null;
  const decided = decidedBy(config.settings, setting, config.writable);
  return (
    <div className="config-row">
      <label className="config-name" htmlFor={`setting-${setting.key}`}>
        <span className="mono">{settingName(setting)}</span>
        {changed && <Tag tone="accent">changed</Tag>}
        {setting.apply === "restart" && (
          <Tag tone="idle" title="Takes effect when the machine's agent next starts">
            after restart
          </Tag>
        )}
      </label>
      <Control
        setting={setting}
        value={value}
        disabled={!form.editable || isFixed(setting)}
        onChange={(next) => form.set(setting.key, next)}
      />
      <span className="field-hint">
        {problem !== null ? (
          <span className="warn">{problem}</span>
        ) : isOneWay(setting, value) ? (
          <span className="warn">From here you can't set it back to {formatValue(setting, setting.value)}.</span>
        ) : (
          <>
            {setting.description} Default: {formatValue(setting, setting.default)}.
          </>
        )}
        {decided !== null && <span className="config-decided">{decided}.</span>}
      </span>
    </div>
  );
}

// One setting's control, from its type alone.
function Control({
  setting,
  value,
  disabled,
  onChange,
}: {
  setting: ConfigSetting;
  value: SettingValue;
  disabled: boolean;
  onChange: (value: SettingValue) => void;
}): JSX.Element {
  const id = `setting-${setting.key}`;
  switch (setting.type) {
    case "boolean":
      return (
        <label className="check">
          <input id={id} type="checkbox" checked={value === true} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
          {value === true ? "On" : "Off"}
        </label>
      );
    case "choice":
      return (
        <select id={id} className="select" value={String(value)} disabled={disabled} onChange={(e) => onChange(e.target.value)}>
          {/* A value the file leaves unset (or one this list doesn't know) still shows. */}
          {!setting.choices.includes(String(value)) && (
            <option value={String(value)} disabled>
              {value === "" ? "(not set)" : String(value)}
            </option>
          )}
          {setting.choices.map((choice) => (
            <option key={choice} value={choice} disabled={choice !== setting.value && setting.refused.includes(choice)}>
              {choice}
            </option>
          ))}
        </select>
      );
    case "integer":
      return (
        <input
          id={id}
          className="input"
          type="number"
          inputMode="numeric"
          min={setting.min}
          max={setting.max}
          step={1}
          value={typeof value === "number" && !Number.isNaN(value) ? value : ""}
          disabled={disabled}
          onChange={(e) => onChange(e.target.value === "" ? Number.NaN : Number(e.target.value))}
        />
      );
    case "text":
      return (
        <input
          id={id}
          className="input"
          value={String(value)}
          maxLength={1024}
          disabled={disabled}
          onChange={(e) => onChange(e.target.value)}
        />
      );
  }
}

// --- Alerts, and the machine itself -------------------------------------------

function AlertsRow({
  dashboard,
  machine,
  secured,
  onChange,
}: {
  dashboard: Dashboard;
  machine: Machine;
  secured: boolean;
  onChange: () => void;
}): JSX.Element {
  const { metrics, metricsActions: actions } = dashboard;
  const { id, owner } = machine;
  const [offline, setOffline] = useState<OfflineRule | null>(null);
  useEffect(() => {
    if (owner) getOfflineAlert(id).then(setOffline, () => {});
  }, [id, owner]);

  // The machine says what it is once somebody watches its numbers.
  const asks = secured && metrics.enabled;
  useEffect(() => {
    if (!asks) return;
    actions.watch(true);
    return () => actions.watch(false);
  }, [actions, asks]);
  const supported = asks && metrics.info?.alerts === true;
  useEffect(() => {
    if (supported) actions.alerts();
  }, [actions, supported]);

  const rules = supported ? (metrics.alerts?.rules ?? null) : null;
  const text = rulesText(offline, rules, owner);
  return (
    <Row
      label={owner ? "Tell me when" : "Its owner is told when"}
      hint={text !== "" ? text : rules === null ? "Not known until it's connected" : "Nothing yet"}
    >
      <button type="button" className="btn" onClick={onChange}>
        {owner || may(machine, "alerts.change") ? "Change" : "See"}
      </button>
    </Row>
  );
}

function Name({ machine }: { machine: Machine }): JSX.Element {
  const [name, setName] = useState(machine.name);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const same = name.trim() === machine.name || name.trim() === "";
  const rename = async (): Promise<void> => {
    if (same || busy) return;
    setBusy(true);
    setError(null);
    try {
      await renameMachine(machine.id, name.trim());
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Row label="Name" hint={`As it's listed here. On its network it's ${machine.hostname}.`} notes={[error]}>
      <input
        className="input plain-name"
        aria-label="Name"
        value={name}
        maxLength={64}
        onChange={(event) => setName(event.target.value)}
        onKeyDown={(event) => {
          if (event.key !== "Enter") return;
          event.preventDefault(); // its settings aren't saved with it
          void rename();
        }}
      />
      <button type="button" className="btn" disabled={same || busy} onClick={() => void rename()}>
        Rename
      </button>
    </Row>
  );
}

function Key({ machine, identity }: { machine: Machine; identity: Identity }): JSX.Element {
  const { print, error } = useKeyPrint(machine, identity);
  return (
    <Row label="Its key" hint="As its fleet's list has it. Every connection is checked against it." notes={[error]}>
      <code className="mono fingerprint">{print ?? "…"}</code>
      <span className="field-hint">
        Kept in: <KeyStorage storage={machine.keyStorage} />
      </span>
    </Row>
  );
}

function Remove({ machine, identity, onRemoved }: { machine: Machine; identity: Identity; onRemoved: () => void }): JSX.Element {
  const [error, setError] = useState<string | null>(null);
  const remove = async (): Promise<void> => {
    setError(null);
    try {
      await whileRemoving(machine.id, () => removeMachine(identity, machine));
      onRemoved();
    } catch (caught) {
      setError(errorMessage(caught));
    }
  };
  return (
    <Row
      label="Remove it"
      hint="Disconnects it and ends everyone's access. It needs a new enrollment code to come back."
      notes={[error]}
    >
      <ConfirmButton confirmLabel="Confirm removal" onConfirm={() => void remove()}>
        Remove
      </ConfirmButton>
    </Row>
  );
}
