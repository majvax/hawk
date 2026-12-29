// The scripts this account keeps (scripts/saved.ts), beside what was sent.
import { type FormEvent, type JSX, useState } from "react";

import { asWhom } from "../accounts.js";
import { languageLabel } from "../scripts/protocol.js";
import type { Saved } from "../scripts/saved.js";
import type { SavedScripts } from "../scripts/useSaved.js";
import { Alert, ConfirmButton, errorMessage } from "../ui.js";

export function SavedList({ scripts, onUse }: { scripts: SavedScripts; onUse: (saved: Saved) => void }): JSX.Element {
  const { status, saved, unreadable } = scripts;
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const problem = error ?? scripts.problem;
  const sought = text.trim().toLowerCase();
  const shown = saved.filter(({ name, script }) => `${name}\n${script}`.toLowerCase().includes(sought));

  const remove = (id: string): void => {
    setError(null);
    scripts.remove(id).catch((caught: unknown) => setError(errorMessage(caught)));
  };

  return (
    <>
      {problem !== null && <Alert>{problem}</Alert>}
      {status === "loading" && problem === null && <p className="empty">Reading your scripts…</p>}
      {status === "locked" && <Unlock onUnlock={scripts.unlock} />}
      {status === "ready" && saved.length === 0 && unreadable.length === 0 && (
        <p className="empty">
          Nothing saved yet. Write a script and choose Save for later: it's here on every device you sign in to, and only
          you can read it.
        </p>
      )}
      {saved.length > 6 && (
        <input
          className="input"
          type="search"
          aria-label="Find saved scripts"
          placeholder="Find saved scripts"
          value={text}
          onChange={(event) => setText(event.target.value)}
        />
      )}
      {(saved.length > 0 || unreadable.length > 0) && (
        <ul className="scripts-saved">
          {shown.map((one) => (
            <li key={one.id}>
              <div>
                <b className="truncate">{one.name}</b>
                <span className="faint">
                  {languageLabel(one.language)}
                  {asWhom(one.account, one.language)} · saved {new Date(one.at).toLocaleDateString([], { dateStyle: "medium" })}
                </span>
                <code className="truncate">{one.script.trim().split("\n", 1)[0]}</code>
              </div>
              <div className="pane-actions">
                <button type="button" className="btn btn-sm" aria-label={`Use ${one.name}`} onClick={() => onUse(one)}>
                  Use
                </button>
                <ConfirmButton small confirmLabel="Remove for good?" onConfirm={() => remove(one.id)}>
                  Remove
                </ConfirmButton>
              </div>
            </li>
          ))}
          {unreadable.map(({ id }) => (
            <li key={id}>
              <span className="muted">One that can't be opened: it's damaged, or was saved with another key.</span>
              <ConfirmButton small confirmLabel="Remove for good?" onConfirm={() => remove(id)}>
                Remove
              </ConfirmButton>
            </li>
          ))}
          {shown.length === 0 && saved.length > 0 && <li className="faint">No saved script matches.</li>}
        </ul>
      )}
    </>
  );
}

// Once in a browser that was signed in before scripts could be saved.
function Unlock({ onUnlock }: { onUnlock: (password: string) => Promise<void> }): JSX.Element {
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await onUnlock(password);
    } catch (caught) {
      setError(errorMessage(caught));
      setBusy(false);
    }
  };
  return (
    <form className="scripts-unlock" onSubmit={(event) => void submit(event)}>
      <p className="prose">
        Saved scripts are encrypted with a key only you have. This browser signed in before it kept that key: enter your
        password once to get it.
      </p>
      <div className="form-row">
        <label className="field">
          <span className="label">Password</span>
          <input
            className="input"
            type="password"
            autoComplete="current-password"
            required
            value={password}
            onChange={(event) => setPassword(event.target.value)}
          />
        </label>
        <button type="submit" className="btn btn-primary" disabled={busy}>
          {busy ? "Unlocking…" : "Unlock"}
        </button>
      </div>
      {error !== null && <Alert>{error}</Alert>}
    </form>
  );
}
