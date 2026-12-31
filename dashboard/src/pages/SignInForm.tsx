// The name and password of one of the computer's accounts. It may be within
// another form, so it isn't one.
import { type JSX, type KeyboardEvent, useState } from "react";

import { type Account, named } from "../accounts.js";
import { type SignIn, sentence } from "../signIn.js";

export function SignInForm({
  name: first = "",
  action = "Sign in",
  onSignIn,
  onDone,
}: {
  name?: string;
  action?: string;
  onSignIn: SignIn;
  onDone: (account: Account) => void;
}): JSX.Element {
  const [name, setName] = useState(first);
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const ready = !busy && name.trim() !== "" && password !== "";

  const submit = async (): Promise<void> => {
    if (!ready) return;
    setBusy(true);
    setProblem(null);
    const given = password;
    setPassword("");
    try {
      onDone(await onSignIn(named(name.trim()), given));
    } catch (error) {
      setProblem(sentence(error instanceof Error ? error.message : String(error)));
    } finally {
      setBusy(false);
    }
  };
  const onKeyDown = (event: KeyboardEvent): void => {
    if (event.key !== "Enter") return;
    event.preventDefault();
    void submit();
  };

  return (
    <div className="sign-in-as" role="group" aria-label="Another account">
      <input
        className="input"
        aria-label="Account"
        placeholder="kim, or CORP\kim"
        autoComplete="off"
        autoCapitalize="off"
        autoCorrect="off"
        spellCheck={false}
        value={name}
        onChange={(event) => setName(event.target.value)}
        onKeyDown={onKeyDown}
      />
      <input
        className="input"
        type="password"
        aria-label="Its password"
        placeholder="Its password"
        // Not this site's: the browser needn't offer to keep it.
        autoComplete="off"
        value={password}
        onChange={(event) => setPassword(event.target.value)}
        onKeyDown={onKeyDown}
      />
      <button type="button" className="btn btn-sm" disabled={!ready} onClick={() => void submit()}>
        {busy ? "Checking…" : action}
      </button>
      {problem !== null && <span className="warn">{problem}</span>}
    </div>
  );
}
