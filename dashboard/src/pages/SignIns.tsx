import { type JSX, useCallback, useEffect, useState } from "react";

import {
  ApiError,
  type SignInAlert,
  answerSignInAlert,
  describeUserAgent,
  formatTime,
  getSignInAlerts,
  setSignInAlerts,
} from "../api.js";
import { newInSignIn } from "../activity.js";
import { Alert, errorMessage } from "../ui.js";

const CHECK_EVERY_MS = 5 * 60 * 1000;

export interface SignInAlerts {
  alert: SignInAlert | null; // the newest unanswered one
  signedOut: boolean; // just answered "not me"
  error: string | null;
  busy: boolean;
  answer: (mine: boolean) => void;
  close: () => void;
}

// Sign-ins to this account from somewhere new, that nobody has answered yet.
// The relay leaves out one about this very session. Looked for on opening
// the dashboard, on coming back to it, and now and then.
export function useSignInAlerts(): SignInAlerts {
  const [alerts, setAlerts] = useState<SignInAlert[]>([]);
  const [signedOut, setSignedOut] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async (): Promise<void> => {
    // An older relay has none; anything else is tried again later.
    await getSignInAlerts().then((view) => setAlerts(view.alerts), () => {});
  }, []);

  useEffect(() => {
    const check = (): void => {
      if (document.visibilityState === "visible") void refresh();
    };
    check();
    const timer = window.setInterval(check, CHECK_EVERY_MS);
    document.addEventListener("visibilitychange", check);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", check);
    };
  }, [refresh]);

  const alert = alerts[0] ?? null;
  const answer = (mine: boolean): void => {
    if (alert === null) return;
    setBusy(true);
    setError(null);
    answerSignInAlert(alert.id, mine)
      .then(
        () => setSignedOut(!mine),
        (caught: unknown) => {
          // Already answered in another tab.
          if (!(caught instanceof ApiError && caught.status === 404)) setError(errorMessage(caught));
        },
      )
      .then(refresh)
      .finally(() => setBusy(false));
  };
  return { alert, signedOut, error, busy, answer, close: () => setSignedOut(false) };
}

export function SignInBanner({ signIns, onSettings }: { signIns: SignInAlerts; onSettings: () => void }): JSX.Element {
  const { alert, signedOut, error, busy, answer, close } = signIns;
  if (signedOut) {
    return (
      <div className="banner" role="alert">
        <span>
          Everything else is signed out. Whoever it was knows your password: change it now, and check your second
          factors.
        </span>
        <button
          type="button"
          className="btn btn-sm"
          onClick={() => {
            close();
            onSettings();
          }}
        >
          Open Settings
        </button>
        <button type="button" className="btn btn-ghost btn-sm" onClick={close}>
          Dismiss
        </button>
      </div>
    );
  }
  if (alert === null) return <></>;
  return (
    <div className="banner" role="alert">
      <span>
        Signed in from {newInSignIn(alert)}: {describeUserAgent(alert.userAgent)} at{" "}
        <span className="mono">{alert.ip}</span>, {formatTime(alert.at)}. Was it you?
        {error !== null && <> ({error})</>}
      </span>
      <button type="button" className="btn btn-sm" disabled={busy} onClick={() => answer(true)}>
        It was me
      </button>
      <button type="button" className="btn btn-sm" disabled={busy} onClick={() => answer(false)}>
        Not me: sign out everywhere else
      </button>
    </div>
  );
}

// Below the list of sessions. Nothing with a relay too old to have it.
export function SignInAlertsSetting(): JSX.Element {
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    getSignInAlerts().then(
      (view) => setEnabled(view.enabled),
      (caught: unknown) => {
        if (!(caught instanceof ApiError && caught.status === 404)) setError(errorMessage(caught));
      },
    );
  }, []);

  const change = async (next: boolean): Promise<void> => {
    setBusy(true);
    setError(null);
    try {
      await setSignInAlerts(next);
      setEnabled(next);
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      {error !== null && <Alert>{error}</Alert>}
      {enabled !== null && (
        <label className="check">
          <input
            type="checkbox"
            checked={enabled}
            disabled={busy}
            onChange={(event) => void change(event.target.checked)}
          />
          Tell me about sign-ins from a new address or browser
        </label>
      )}
    </>
  );
}
