import { type FormEvent, type JSX, useEffect, useState } from "react";

import { type AccountNetworks, getNetworks, setNetworks } from "../api.js";
import { parseNetworks } from "../networks.js";
import { Alert, errorMessage } from "../ui.js";

// Where this account may be used from. The relay does the checking, and
// refuses lists that would shut out whoever is saving them.
export function NetworksSection({ onChanged }: { onChanged: () => Promise<void> }): JSX.Element {
  const [saved, setSaved] = useState<AccountNetworks | null>(null);
  const [allow, setAllow] = useState("");
  const [deny, setDeny] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const [busy, setBusy] = useState(false);

  const show = (networks: AccountNetworks): void => {
    setSaved(networks);
    setAllow(networks.allow.join("\n"));
    setDeny(networks.deny.join("\n"));
  };

  useEffect(() => {
    getNetworks().then(show, (caught: unknown) => setError(errorMessage(caught)));
  }, []);

  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    setDone(false);
    try {
      show(await setNetworks(parseNetworks(allow), parseNetworks(deny)));
      setDone(true);
      await onChanged();
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };

  const address = saved?.address ?? null;
  const edit = (set: (text: string) => void) => (text: string) => {
    setDone(false);
    set(text);
  };

  return (
    <section className="section">
      <div className="section-aside">
        <h2>Allowed networks</h2>
        <p>
          Limit where this account can be used from. Anywhere else, signing in is refused and open sessions stop
          working. Your machines aren't affected.
        </p>
      </div>
      <form className="section-main form-grid" onSubmit={(e) => void submit(e)}>
        <label className="field">
          <span className="label">Only allow</span>
          <textarea
            className="input mono networks-input"
            spellCheck={false}
            placeholder="Anywhere"
            value={allow}
            onChange={(e) => edit(setAllow)(e.target.value)}
            disabled={saved === null}
          />
          <span className="field-hint">
            One address or network per line, such as 203.0.113.9 or 2001:db8:12::/48. Empty allows everywhere.
          </span>
        </label>
        <label className="field">
          <span className="label">Never allow</span>
          <textarea
            className="input mono networks-input"
            spellCheck={false}
            placeholder="None"
            value={deny}
            onChange={(e) => edit(setDeny)(e.target.value)}
            disabled={saved === null}
          />
          <span className="field-hint">Wins over the list above.</span>
        </label>
        {address !== null && (
          <span className="cell">
            <span>
              Your address now: <span className="mono">{address}</span>
            </span>
            {!parseNetworks(allow).includes(address) && (
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => edit(setAllow)([...parseNetworks(allow), address].join("\n"))}
              >
                Add to allowed
              </button>
            )}
          </span>
        )}
        {error !== null && <Alert>{error}</Alert>}
        {done && <Alert ok>Saved.</Alert>}
        <div>
          <button type="submit" className="btn btn-primary" disabled={busy || saved === null}>
            {busy ? "Saving…" : "Save networks"}
          </button>
        </div>
      </form>
    </section>
  );
}
