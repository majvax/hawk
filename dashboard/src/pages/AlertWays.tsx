// Settings: how this account is told that something is up with a machine
// while no dashboard is open. Which machine tells what is on the machine's
// own Alerts tab.
import { type FormEvent, type JSX, useCallback, useEffect, useState } from "react";

import { type AlertWay, type AlertWays, WAY_KINDS, type WayKind, offered, wayLabel } from "../analytics/machineAlerts.js";
import { ApiError, addAlertWay, confirmAlertWay, getAlertWays, removeAlertWay, testAlertWay } from "../api.js";
import { Alert, Tag, errorMessage } from "../ui.js";

function WayRow({ way, onChanged }: { way: AlertWay; onChanged: () => Promise<void> }): JSX.Element {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [sent, setSent] = useState(false);
  const [code, setCode] = useState("");
  const confirmed = way.confirmed !== false;

  const run = async (action: () => Promise<void>): Promise<boolean> => {
    setBusy(true);
    setError(null);
    setSent(false);
    try {
      await action();
      return true;
    } catch (caught) {
      setError(errorMessage(caught));
      return false;
    } finally {
      setBusy(false);
      await onChanged().catch(() => {});
    }
  };

  return (
    <li className="way">
      <div className="way-line">
        <span className="way-name">{way.name}</span>
        <Tag>{wayLabel(way.kind)}</Tag>
        {way.host !== null && <span className="muted mono way-host">{way.host}</span>}
        <span className="way-actions">
          {confirmed && (
            <button
              type="button"
              className="btn btn-sm"
              disabled={busy}
              onClick={() => void run(() => testAlertWay(way.id)).then(setSent)}
            >
              Send a test
            </button>
          )}
          <button
            type="button"
            className="btn btn-sm btn-danger"
            disabled={busy}
            onClick={() => void run(() => removeAlertWay(way.id))}
          >
            Remove
          </button>
        </span>
      </div>
      {!confirmed && (
        <form
          className="way-line"
          onSubmit={(event) => {
            event.preventDefault();
            void run(() => confirmAlertWay(way.id, code)).then(() => setCode(""));
          }}
        >
          <label className="way-code">
            <span>The code it was sent</span>
            <input
              className="input mono"
              inputMode="numeric"
              autoComplete="one-time-code"
              required
              maxLength={8}
              placeholder="123456"
              value={code}
              onChange={(event) => setCode(event.target.value)}
            />
          </label>
          <button type="submit" className="btn btn-sm btn-primary" disabled={busy}>
            Confirm
          </button>
        </form>
      )}
      {error !== null && <Alert>{error}</Alert>}
      {sent && <Alert ok>Sent. It should be there in a moment.</Alert>}
      {error === null && !sent && way.lastError !== null && (
        <span className="field-hint">The last alert didn't get through: {way.lastError}</span>
      )}
    </li>
  );
}

export function AlertWaysSection(): JSX.Element | null {
  const [view, setView] = useState<AlertWays | null>(null);
  const [unsupported, setUnsupported] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [kind, setKind] = useState<WayKind>("ntfy");
  const [name, setName] = useState("");
  const [address, setAddress] = useState("");
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async (): Promise<void> => setView(await getAlertWays()), []);

  useEffect(() => {
    refresh().catch((caught: unknown) => {
      if (caught instanceof ApiError && caught.status === 404) setUnsupported(true);
      else setError(errorMessage(caught));
    });
  }, [refresh]);

  // A relay too old to have it.
  if (unsupported) return null;

  const about = WAY_KINDS.find((way) => way.kind === kind);
  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await addAlertWay(kind, name.trim() === "" ? wayLabel(kind) : name.trim(), kind === "email" ? "" : address.trim());
      setName("");
      setAddress("");
      await refresh();
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="section">
      <div className="section-aside">
        <h2>Alerts</h2>
        <p>
          How to tell you that something is up with one of your machines, with no dashboard open. Choose what each
          machine tells, and by which of these, on its Alerts tab.
        </p>
        <p>What's sent is read by this server and by the service that carries it.</p>
      </div>
      <div className="section-main form-grid">
        {view !== null && view.ways.length > 0 && (
          <ul className="ways" aria-label="Ways to tell you">
            {view.ways.map((way) => (
              <WayRow key={way.id} way={way} onChanged={refresh} />
            ))}
          </ul>
        )}
        <form className="form-grid" onSubmit={(event) => void submit(event)}>
          <div className="form-row">
            <label className="field">
              <span className="label">Tell me by</span>
              <select className="input" value={kind} onChange={(event) => setKind(event.target.value as WayKind)}>
                {WAY_KINDS.map((way) => (
                  <option key={way.kind} value={way.kind} disabled={!offered(way.kind, view)}>
                    {way.label}
                  </option>
                ))}
              </select>
            </label>
            <label className="field">
              <span className="label">Name</span>
              <input
                className="input"
                maxLength={40}
                placeholder={wayLabel(kind)}
                value={name}
                onChange={(event) => setName(event.target.value)}
              />
            </label>
          </div>
          {kind !== "email" && (
            <label className="field">
              <span className="label">{kind === "sms" ? "Number" : "Address"}</span>
              <input
                className="input mono"
                type={kind === "sms" ? "tel" : "url"}
                required
                autoComplete={kind === "sms" ? "tel" : "off"}
                spellCheck={false}
                placeholder={about?.example}
                value={address}
                onChange={(event) => setAddress(event.target.value)}
              />
            </label>
          )}
          <span className="field-hint">{about?.hint}</span>
          {view !== null && !view.email && (
            <span className="field-hint">
              Email needs a server that sends it, and an address you've confirmed.
            </span>
          )}
          {view !== null && view.sms !== true && (
            <span className="field-hint">Text messages need a server that sends them.</span>
          )}
          <span className="field-hint">
            An Android phone can also be told directly: in Hawk's app, open Settings, then Alerts.
          </span>
          {error !== null && <Alert>{error}</Alert>}
          <div>
            <button type="submit" className="btn btn-primary" disabled={busy || view === null}>
              {busy ? "Adding…" : "Add"}
            </button>
          </div>
        </form>
      </div>
    </section>
  );
}
