// A machine's Alerts tab: what to tell its owner with no dashboard open.
// Offline is the relay's to notice, so its owner can set it at any time; the
// rest the machine checks by itself, and is set over the secured view. It's
// the owner's ways that are told, so only they choose among them.
import { type JSX, type ReactNode, useEffect, useState } from "react";

import {
  type AlertWay,
  type MachineRules,
  type OfflineRule,
  RULE_FIELDS,
  type RuleKind,
  silentRules,
  toggled,
  usableWays,
  wayLabel,
  withKnownWays,
} from "../analytics/machineAlerts.js";
import type { MetricsState } from "../analytics/metrics.js";
import { ApiError, getAlertWays, getOfflineAlert, setOfflineAlert } from "../api.js";
import { may } from "../permissions.js";
import type { Machine } from "../protocol.js";
import { Alert, errorMessage } from "../ui.js";
import type { MetricsActions } from "../useDashboard.js";
import { NumberField } from "./Alerts.js";

// Which ways a rule tells.
function Tell({
  ways,
  told,
  label,
  onChange,
}: {
  ways: AlertWay[];
  told: string[];
  label: string;
  onChange: (told: string[]) => void;
}): JSX.Element {
  return (
    <span className="tell" role="group" aria-label={label}>
      {ways.length === 0 && <span className="field-hint">Nobody to tell yet.</span>}
      {ways.map((way) => (
        <label key={way.id} className="check" title={wayLabel(way.kind)}>
          <input
            type="checkbox"
            checked={told.includes(way.id)}
            onChange={(event) => onChange(toggled(told, way.id, event.target.checked))}
          />
          {way.name}
        </label>
      ))}
    </span>
  );
}

function OfflineAlert({ machine, ways }: { machine: Machine; ways: AlertWay[] }): JSX.Element {
  const [rule, setRule] = useState<OfflineRule | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    getOfflineAlert(machine.id).then(setRule, (caught: unknown) => setError(errorMessage(caught)));
  }, [machine.id]);

  const change = (patch: Partial<OfflineRule>): void => {
    setSaved(false);
    setRule((previous) => previous && { ...previous, ...patch });
  };
  const save = async (): Promise<void> => {
    if (rule === null) return;
    setBusy(true);
    setError(null);
    try {
      await setOfflineAlert(machine.id, {
        ...rule,
        tell: rule.tell.filter((id) => ways.some((way) => way.id === id)),
      });
      setSaved(true);
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="block">
      <div className="block-head">
        <span className="label">Offline</span>
      </div>
      <p className="prose muted">The server notices this one, so it can be changed while the machine is off.</p>
      {rule !== null && (
        <>
          <div className="alert-rule">
            <label className="check">
              <input
                type="checkbox"
                checked={rule.enabled}
                onChange={(event) => change({ enabled: event.target.checked })}
              />
              Offline for
            </label>
            <NumberField
              label="Offline minutes"
              value={Math.round(rule.seconds / 60)}
              min={1}
              max={1440}
              unit="min"
              disabled={!rule.enabled}
              onChange={(minutes) => change({ seconds: Math.round(minutes) * 60 })}
            />
            {rule.enabled && (
              <Tell
                ways={ways}
                told={rule.tell}
                label="Who's told when it's offline"
                onChange={(tell) => change({ tell })}
              />
            )}
          </div>
          <label className="check">
            <input type="checkbox" checked={rule.over} onChange={(event) => change({ over: event.target.checked })} />
            Tell me when it's back, too
          </label>
          {rule.enabled && rule.tell.length === 0 && ways.length > 0 && <span className="field-hint">Choose who to tell.</span>}
          <div>
            <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void save()}>
              {busy ? "Saving…" : "Save"}
            </button>
          </div>
        </>
      )}
      {saved && <Alert ok>Saved.</Alert>}
      {error !== null && <Alert>{error}</Alert>}
    </section>
  );
}

function NumbersAlerts({
  metrics,
  actions,
  ways,
  editable,
}: {
  metrics: MetricsState;
  actions: MetricsActions;
  ways: AlertWay[] | null; // null for all but the owner
  editable: boolean;
}): JSX.Element {
  const { alerts } = metrics;
  const supported = metrics.info?.alerts === true;
  const [draft, setDraft] = useState<MachineRules | null>(null);
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);

  // The machine says what it is once somebody watches its numbers.
  useEffect(() => {
    actions.watch(true);
    return () => actions.watch(false);
  }, [actions]);
  useEffect(() => {
    if (supported) actions.alerts();
  }, [actions, supported]);
  // Its answer, to asking and to saving alike, is what it now has.
  useEffect(() => {
    if (alerts === null) return;
    setDraft(alerts.rules);
    setSaving((was) => {
      if (was) setSaved(true);
      return false;
    });
  }, [alerts]);
  useEffect(() => {
    if (metrics.error !== null) setSaving(false);
  }, [metrics.error]);

  if (metrics.info === null) return <div className="empty">Asking the machine…</div>;
  if (!supported) {
    return <div className="empty">This machine's Hawk can't watch its own numbers yet. Update it to use this.</div>;
  }
  if (draft === null || alerts === null) return <div className="empty">Asking the machine…</div>;

  const change = (patch: Partial<MachineRules>): void => {
    setSaved(false);
    setDraft({ ...draft, ...patch });
  };
  const rule = (kind: RuleKind, patch: Partial<MachineRules[RuleKind]>): void =>
    change({ [kind]: { ...draft[kind], ...patch } });
  const known = (rules: MachineRules): MachineRules => (ways === null ? rules : withKnownWays(rules, ways));
  const silent = ways === null || ways.length === 0 ? [] : silentRules(known(draft));

  return (
    <>
      <div className="alert-rules">
        {RULE_FIELDS.map(({ kind, label, unit, min, max, timed }) => {
          const { enabled, limit, seconds, tell } = draft[kind];
          return (
            <div key={kind} className="alert-rule">
              <label className="check">
                <input
                  type="checkbox"
                  checked={enabled}
                  disabled={!editable}
                  onChange={(event) => rule(kind, { enabled: event.target.checked })}
                />
                {label}
              </label>
              <NumberField
                label={`${label}, limit`}
                value={limit}
                min={min}
                max={max}
                unit={unit}
                disabled={!enabled || !editable}
                onChange={(value) => rule(kind, { limit: value })}
              />
              {timed && (
                <>
                  <span className="muted">for</span>
                  <NumberField
                    label={`${label}, seconds`}
                    value={seconds}
                    min={1}
                    max={3600}
                    unit="s"
                    disabled={!enabled || !editable}
                    onChange={(value) => rule(kind, { seconds: Math.round(value) })}
                  />
                </>
              )}
              {enabled && ways !== null && (
                <Tell
                  ways={ways}
                  told={tell}
                  label={`Who's told: ${label}`}
                  onChange={(told) => rule(kind, { tell: told })}
                />
              )}
            </div>
          );
        })}
      </div>
      <label className="check">
        <input type="checkbox" checked={draft.over} disabled={!editable} onChange={(event) => change({ over: event.target.checked })} />
        {ways === null ? "Say" : "Tell me"} when it's back to normal, too
      </label>
      {ways !== null && ways.length > 0 && (
        <div className="alert-notify">
          <span className="label">Without details</span>
          <Tell
            ways={ways}
            told={draft.discreet}
            label="Told without details"
            onChange={(discreet) => change({ discreet })}
          />
          <span className="field-hint">These only hear that the machine needs attention, not why.</span>
        </div>
      )}
      {silent.length > 0 && (
        <span className="field-hint">
          On, but telling nobody: {silent.map((field) => field.label.toLowerCase()).join(", ")}. It's still written
          below.
        </span>
      )}
      <div hidden={!editable}>
        <button
          type="button"
          className="btn btn-primary"
          disabled={saving}
          onClick={() => {
            setSaved(false);
            setSaving(actions.setAlerts(known(draft)));
          }}
        >
          {saving ? "Saving…" : "Save on the machine"}
        </button>
      </div>
      {saved && <Alert ok>The machine has it.</Alert>}
      {metrics.error !== null && <Alert>{metrics.error}</Alert>}
      <div className="block-head">
        <span className="label">What happened</span>
      </div>
      {alerts.log.length === 0 ? (
        <span className="muted">Nothing so far.</span>
      ) : (
        <ul className="alert-log">
          {alerts.log.map((entry) => (
            <li key={`${entry.t}-${entry.kind}-${entry.fired}`} className={entry.fired ? "tone-err" : "tone-ok"}>
              <time dateTime={new Date(entry.t).toISOString()}>{new Date(entry.t).toLocaleString()}</time>
              <span>{entry.message}</span>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}

export function MachineAlertsPanel({
  machine,
  metrics,
  actions,
  secured,
  onHere,
  notConnected,
}: {
  machine: Machine;
  metrics: MetricsState;
  actions: MetricsActions;
  secured: boolean;
  onHere: () => void; // what this browser checks by itself
  notConnected: ReactNode;
}): JSX.Element {
  const [ways, setWays] = useState<AlertWay[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const mine = machine.owner;
  useEffect(() => {
    if (!mine) return;
    getAlertWays().then(
      (view) => setWays(usableWays(view.ways)),
      (caught: unknown) =>
        setError(
          caught instanceof ApiError && caught.status === 404
            ? "This server is too old to pass alerts on. Update it to use this."
            : errorMessage(caught),
        ),
    );
  }, [mine]);

  const here = (
    <section className="block">
      <div className="block-head">
        <span className="label">In this browser</span>
      </div>
      <p className="prose muted">Warnings on this page while the dashboard is open, and nowhere else.</p>
      <div>
        <button type="button" className="btn" onClick={onHere}>
          Set up
        </button>
      </div>
    </section>
  );
  if (error !== null) {
    return (
      <div className="pane-body">
        <Alert>{error}</Alert>
        {here}
      </div>
    );
  }
  if (mine && ways === null) return <div className="empty">Loading…</div>;

  return (
    <div className="pane-body">
      {ways?.length === 0 && (
        <p className="prose">First add a way to tell you, such as email or ntfy, under Alerts in your own Settings.</p>
      )}
      {ways !== null && <OfflineAlert key={machine.id} machine={machine} ways={ways} />}
      <section className="block">
        <div className="block-head">
          <span className="label">Its numbers</span>
        </div>
        <p className="prose muted">
          The machine checks these itself, whether or not anyone is connected, and tells
          {mine ? " you by the ways you choose" : " its owner, by the ways they chose"}.
        </p>
        {!secured && notConnected}
        {secured && !metrics.enabled && <div className="empty">This machine's config has its analytics off.</div>}
        {secured && metrics.enabled && <NumbersAlerts metrics={metrics} actions={actions} ways={ways} editable={may(machine, "alerts.change")} />}
      </section>
      {here}
    </div>
  );
}
