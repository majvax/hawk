import { type FormEvent, type JSX, type ReactNode, useEffect, useState } from "react";

import { ApiError, type InviteInfo, type User, getInvite, getJoining, verifyEmail } from "../api.js";
import { type Joining, type Waits, offer, whatNext } from "../joining.js";
import { OperatorsSeeNote } from "./OperatorsSee.js";
import { type Entered, type Identity, type LoginStep, logIn, logOut, signUp, unlock } from "../security/keys.js";
import {
  STANDALONE,
  checkRelayProtocol,
  docsUrl,
  forgetRelay,
  leaveRelay,
  normalizeRelay,
  relayHost,
  rememberedRelays,
  useRelay,
} from "../relay.js";
import { CodeField, PasskeyElsewhere, PasskeyOption } from "../security/stepUp.js";
import { Alert, Corners, Logo } from "../ui.js";

const MIN_PASSWORD_LENGTH = 10; // mirrors auth::MIN_PASSWORD_LEN

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : "something went wrong";
}

// Why signing in was refused. The relay only says "not allowed" for a
// disabled account; its other refusals (the account's allowed networks) say
// why themselves.
function signInError(error: unknown): string {
  const disabled = error instanceof ApiError && error.status === 403 && error.message === "not allowed";
  return disabled ? "this account is disabled" : errorMessage(error);
}

// Who can join this relay, and what those who run it see. Null until it says,
// "unknown" if it can't.
function useJoining(): Joining | "unknown" | null {
  const [joining, setJoining] = useState<Joining | "unknown" | null>(null);
  useEffect(() => {
    getJoining().then(setJoining, () => setJoining("unknown"));
  }, []);
  return joining;
}

// Every signed-out screen: the mark large on the left, the form on the
// right (stacked on a narrow screen).
function AuthFrame({
  title,
  onSubmit,
  children,
}: {
  title: string;
  onSubmit?: (event: FormEvent) => void;
  children: ReactNode;
}): JSX.Element {
  const body = (
    <>
      <Corners />
      <h1>{title}</h1>
      {children}
    </>
  );
  return (
    <main className="auth">
      <div className="auth-hero">
        <Logo size={280} />
        <div className="auth-wordmark">
          <span className="brand-name">HAWK</span>
          <span className="mono faint">{relayHost()}</span>
        </div>
      </div>
      <div className="auth-side">
        {onSubmit === undefined ? (
          <div className="auth-panel">{body}</div>
        ) : (
          <form className="auth-panel" onSubmit={onSubmit}>
            {body}
          </form>
        )}
      </div>
    </main>
  );
}

export function LoginPage({
  onLogin,
  onJoin,
}: {
  onLogin: (entered: Entered) => void;
  onJoin: () => void;
}): JSX.Element {
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const joining = useJoining();
  const join = joining === null || joining === "unknown" ? null : offer(joining);
  // Set once the password was right and a second factor is still needed.
  const [second, setSecond] = useState<SecondFactor | null>(null);

  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const step = await logIn(email, password);
      if (step.kind === "entered") onLogin(step.entered);
      else setSecond(step);
    } catch (caught) {
      setError(signInError(caught));
    } finally {
      setBusy(false);
    }
  };

  if (second !== null) {
    return (
      <SecondStep
        email={email}
        step={second}
        onLogin={onLogin}
        onRestart={() => {
          setSecond(null);
          setPassword("");
        }}
      />
    );
  }

  return (
    <AuthFrame title="Sign in" onSubmit={(e) => void submit(e)}>
      <label className="field">
        <span className="label">Email</span>
        <input
          className="input"
          type="email"
          autoComplete="username"
          value={email}
          onChange={(e) => setEmail(e.target.value)}
          required
          autoFocus
        />
      </label>
      <label className="field">
        <span className="label">Password</span>
        <input
          className="input"
          type="password"
          autoComplete="current-password"
          value={password}
          onChange={(e) => setPassword(e.target.value)}
          required
        />
      </label>
      {error !== null && <Alert>{error}</Alert>}
      <button type="submit" className="btn btn-primary btn-block" disabled={busy}>
        {busy ? "Unlocking…" : "Log in"}
      </button>
      {join !== null && (
        <button type="button" className="btn btn-block" onClick={onJoin}>
          {join}
        </button>
      )}
      <p className="auth-foot">
        {join === null && "Accounts are by invitation only. Ask this relay's admin for an invite link. "}Your password never leaves this
        browser: it unlocks the key your screen is encrypted with. Setting up? Read the{" "}
        <a href={docsUrl("/docs")} target={STANDALONE ? "_blank" : undefined} rel="noopener">
          docs
        </a>
        .
      </p>
      {STANDALONE && (
        <button
          type="button"
          className="btn btn-ghost btn-block"
          onClick={() => {
            leaveRelay();
            window.location.reload();
          }}
        >
          Use another relay
        </button>
      )}
    </AuthFrame>
  );
}

// A standalone dashboard (the desktop app, a static host) asks which relay
// to use. The relay's owner has to list this dashboard's origin in
// HAWK_ALLOWED_ORIGINS for it to answer.
export function RelayPage(): JSX.Element {
  const [address, setAddress] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [known, setKnown] = useState(rememberedRelays);

  const connect = async (relay: string): Promise<void> => {
    setBusy(true);
    setError(null);
    try {
      const response = await fetch(`${relay}/api/version`);
      if (!response.ok && response.status !== 404) throw new Error(`the relay answered ${response.status}`);
    } catch {
      setError(
        `Can't reach ${relay}, or it doesn't accept this app. Check the address, and that the relay's owner added ` +
          `${window.location.origin} to HAWK_ALLOWED_ORIGINS.`,
      );
      setBusy(false);
      return;
    }
    useRelay(relay);
    const mismatch = await checkRelayProtocol();
    if (mismatch !== null) {
      setError(mismatch);
      leaveRelay();
      setBusy(false);
      return;
    }
    window.location.reload();
  };

  const submit = (event: FormEvent): void => {
    event.preventDefault();
    const relay = normalizeRelay(address);
    if (relay === null) {
      setError("That isn't an address like relay.example.com or https://relay.example.com:8443.");
      return;
    }
    void connect(relay);
  };

  return (
    <AuthFrame title="Connect to a relay" onSubmit={submit}>
      <label className="field">
        <span className="label">Relay address</span>
        <input
          className="input mono"
          placeholder="relay.example.com"
          autoComplete="url"
          spellCheck={false}
          value={address}
          onChange={(e) => setAddress(e.target.value)}
          required
          autoFocus
        />
      </label>
      {error !== null && <Alert>{error}</Alert>}
      <button type="submit" className="btn btn-primary btn-block" disabled={busy}>
        {busy ? "Connecting…" : "Connect"}
      </button>
      {known.length > 0 && (
        <div className="field">
          <span className="label">Recent</span>
          {known.map((relay) => (
            <div key={relay} className="form-row" style={{ flexWrap: "nowrap", alignItems: "center" }}>
              <button
                type="button"
                className="btn btn-ghost btn-sm mono truncate"
                style={{ flex: 1, justifyContent: "flex-start" }}
                disabled={busy}
                onClick={() => void connect(relay)}
              >
                {relay.replace(/^https:\/\//, "")}
              </button>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                title="Forget this relay and its session"
                onClick={() => {
                  forgetRelay(relay);
                  setKnown(rememberedRelays());
                }}
              >
                Forget
              </button>
            </div>
          ))}
        </div>
      )}
      <p className="auth-foot">
        The relay's address is the one its owner gave you, the same one the dashboard opens at in a browser.
      </p>
    </AuthFrame>
  );
}

type SecondFactor = Extract<LoginStep, { kind: "code" }>;

// The password was right; the account has a second factor too. A passkey,
// when it has one this page can use, is offered first.
function SecondStep({
  email,
  step,
  onLogin,
  onRestart,
}: {
  email: string;
  step: SecondFactor;
  onLogin: (entered: Entered) => void;
  onRestart: () => void;
}): JSX.Element {
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [remember, setRemember] = useState(false);
  const { withPasskey, rememberDays } = step;

  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      onLogin(await step.finish(code, remember));
    } catch (caught) {
      setError(signInError(caught));
      setBusy(false);
    }
  };

  const usePasskey = async (): Promise<void> => {
    if (withPasskey === null) return;
    try {
      onLogin(await withPasskey(remember));
    } catch (caught) {
      if (caught instanceof ApiError) throw new Error(signInError(caught));
      throw caught;
    }
  };

  return (
    <AuthFrame title="Second factor" onSubmit={(e) => void submit(e)}>
      <p className="prose">
        Signing in as <span className="mono">{email}</span>.{" "}
        {withPasskey !== null
          ? "Use your passkey, or enter the code your authenticator app shows for this relay."
          : "Enter the code your authenticator app shows for this relay."}
      </p>
      {rememberDays !== null && (
        <label className="check">
          <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
          Trust this browser: don't ask here for {rememberDays === 1 ? "a day" : `${rememberDays} days`}
        </label>
      )}
      {withPasskey !== null && <PasskeyOption onUse={usePasskey} />}
      {step.passkeyElsewhere && <PasskeyElsewhere />}
      <CodeField
        value={code}
        onChange={setCode}
        hint="Lost your phone? Enter one of the recovery codes you saved instead."
        autoFocus={withPasskey === null}
      />
      {error !== null && <Alert>{error}</Alert>}
      <button type="submit" className={withPasskey !== null ? "btn btn-block" : "btn btn-primary btn-block"} disabled={busy}>
        {busy ? "Checking…" : "Sign in"}
      </button>
      <button type="button" className="btn btn-ghost btn-block" onClick={onRestart}>
        Start over
      </button>
    </AuthFrame>
  );
}

// A verification link from an email, opened in whichever browser: it
// needs no session.
export function VerifyEmailPage({ token, onDone }: { token: string; onDone: () => void }): JSX.Element {
  const [state, setState] = useState<"checking" | "done" | "approval" | string>("checking");

  useEffect(() => {
    verifyEmail(token).then(
      ({ approval }) => setState(approval ? "approval" : "done"),
      (caught: unknown) => setState(errorMessage(caught)),
    );
  }, [token]);

  if (state === "checking") {
    return (
      <AuthFrame title="Confirming your email">
        <p className="muted">One moment…</p>
      </AuthFrame>
    );
  }
  const confirmed = state === "done" || state === "approval";
  return (
    <AuthFrame title={confirmed ? "Email confirmed" : "Link not valid"}>
      {confirmed ? (
        <Alert ok>
          Your email address is confirmed.{" "}
          {state === "approval"
            ? "Whoever runs this relay still has to approve your account. You'll get an email when they have."
            : "Machines can now be shared with this account."}
        </Alert>
      ) : (
        <p className="prose">{state}. Sign in to get a new one.</p>
      )}
      <button type="button" className="btn btn-primary btn-block" onClick={onDone}>
        Continue
      </button>
    </AuthFrame>
  );
}

// Signed in, but this browser doesn't hold the account's key (site data
// cleared, or signed in before keys existed): the password unlocks it.
export function UnlockPage({
  user,
  onUnlock,
  onLogOut,
}: {
  user: User;
  onUnlock: (identity: Identity) => void;
  onLogOut: () => void;
}): JSX.Element {
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      onUnlock(await unlock(user, password));
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };

  return (
    <AuthFrame title="Unlock your key" onSubmit={(e) => void submit(e)}>
      <p className="prose">
        Signed in as <span className="mono">{user.email}</span>. Enter your password to unlock the key your machines
        are encrypted with in this browser.
      </p>
      <label className="field">
        <span className="label">Password</span>
        <input
          className="input"
          type="password"
          autoComplete="current-password"
          value={password}
          onChange={(e) => setPassword(e.target.value)}
          required
          autoFocus
        />
      </label>
      {error !== null && <Alert>{error}</Alert>}
      <button type="submit" className="btn btn-primary btn-block" disabled={busy}>
        {busy ? "Unlocking…" : "Unlock"}
      </button>
      <button type="button" className="btn btn-ghost btn-block" onClick={() => void logOut().finally(onLogOut)}>
        Log out
      </button>
    </AuthFrame>
  );
}

// With an invite's token, or null to join without one.
export function SignupPage({
  token,
  onSignup,
  onLeave,
}: {
  token: string | null;
  onSignup: (entered: Entered) => void;
  onLeave: () => void;
}): JSX.Element {
  const said = useJoining();
  const joining = said === "unknown" ? null : said;
  const [invite, setInvite] = useState<InviteInfo | "invalid" | null>(null);
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [waits, setWaits] = useState<Waits | null>(null);

  useEffect(() => {
    if (token === null) return;
    getInvite(token).then(
      (found) => {
        setInvite(found);
        setEmail(found.email ?? "");
      },
      () => setInvite("invalid"),
    );
  }, [token]);

  // Somebody has to approve it.
  const asks = token === null && joining?.who === "approved";
  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    if (password !== confirm) {
      setError("passwords don't match");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const made = await signUp(token, email, password, asks ? note : "");
      if ("waits" in made) setWaits(made.waits);
      else onSignup(made);
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };

  if (waits !== null) {
    return (
      <AuthFrame title={waits.confirm ? "Check your email" : "Your request is sent"}>
        {whatNext(waits, email.trim()).map((sentence) => (
          <p key={sentence} className="prose">
            {sentence}
          </p>
        ))}
        <button type="button" className="btn btn-block" onClick={onLeave}>
          Go to sign in
        </button>
      </AuthFrame>
    );
  }
  if (token === null && (said === "unknown" || joining?.who === "invited")) {
    return (
      <AuthFrame title="By invitation only">
        <p className="prose">This relay doesn't let people join by themselves. Ask whoever runs it for an invite link.</p>
        <button type="button" className="btn btn-block" onClick={onLeave}>
          Go to sign in
        </button>
      </AuthFrame>
    );
  }
  if (token === null ? joining === null : invite === null) {
    return (
      <AuthFrame title={token === null ? "One moment" : "Checking invite"}>
        <p className="muted">One moment…</p>
      </AuthFrame>
    );
  }
  if (invite === "invalid") {
    return (
      <AuthFrame title="Invite not valid">
        <p className="prose">This invite link has expired or was already used. Ask whoever sent it for a new one.</p>
        <a className="btn btn-block" href="/" style={{ textDecoration: "none" }}>
          Go to login
        </a>
      </AuthFrame>
    );
  }

  const grantsAdmin = invite !== null && invite.grantsAdmin;
  const theirs = invite?.email != null;
  return (
    <AuthFrame
      title={grantsAdmin ? "Create the admin account" : asks ? "Ask for an account" : "Create your account"}
      onSubmit={(e) => void submit(e)}
    >
      {grantsAdmin && <p className="prose">This account will manage this Hawk server and invite others.</p>}
      {asks && <p className="prose">Whoever runs this relay has to approve it before you can sign in.</p>}
      <label className="field">
        <span className="label">Email</span>
        <input
          className="input"
          type="email"
          autoComplete="username"
          value={email}
          onChange={(e) => setEmail(e.target.value)}
          required
          readOnly={theirs}
          autoFocus={!theirs}
        />
        {theirs && <span className="field-hint">The invite is for this address.</span>}
      </label>
      <label className="field">
        <span className="label">Password</span>
        <input
          className="input"
          type="password"
          autoComplete="new-password"
          minLength={MIN_PASSWORD_LENGTH}
          value={password}
          onChange={(e) => setPassword(e.target.value)}
          required
          autoFocus={theirs}
        />
        <span className="field-hint">At least {MIN_PASSWORD_LENGTH} characters.</span>
      </label>
      <label className="field">
        <span className="label">Confirm password</span>
        <input
          className="input"
          type="password"
          autoComplete="new-password"
          value={confirm}
          onChange={(e) => setConfirm(e.target.value)}
          required
        />
      </label>
      {asks && (
        <label className="field">
          <span className="label">Who you are</span>
          <input
            className="input"
            maxLength={200}
            placeholder="Optional. For example: Kim, from work"
            value={note}
            onChange={(e) => setNote(e.target.value)}
          />
          <span className="field-hint">For whoever approves it.</span>
        </label>
      )}
      {!grantsAdmin && joining !== null && <OperatorsSeeNote sees={joining.operators} />}
      {error !== null && <Alert>{error}</Alert>}
      <button type="submit" className="btn btn-primary btn-block" disabled={busy}>
        {busy ? "One moment…" : asks ? "Ask for it" : "Create account"}
      </button>
      {token === null && (
        <button type="button" className="btn btn-ghost btn-block" onClick={onLeave}>
          Back to sign in
        </button>
      )}
    </AuthFrame>
  );
}
