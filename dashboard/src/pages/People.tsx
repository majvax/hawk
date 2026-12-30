// Giving somebody something: whose account it is, by its email, with the key
// first seen for it, and for how long. For shares and for groups.
import { type JSX, useEffect, useState } from "react";

import { describeLimits, lookupUserKey } from "../api.js";
import { fingerprint, fromBase64 } from "../security/crypto.js";
import { type PinStatus, checkContact, trustContact } from "../security/keystore.js";
import { Alert, Tag } from "../ui.js";

// --- Whose account ------------------------------------------------------------

// Somebody whose key isn't the one first seen for them.
interface KeyChange {
  email: string;
  publicKey: string;
  pinned: string; // fingerprints
  current: string;
}

export class KeyChangedError extends Error {
  constructor(readonly change: KeyChange) {
    super(`${change.email}'s key changed since it was first seen here`);
  }
}

// The account's address and key, if the key is the one pinned for them.
export async function recipient(email: string): Promise<{ person: string; address: string }> {
  const target = await lookupUserKey(email);
  if (target.publicKey === null) {
    throw new Error("that account hasn't set up its key yet; ask them to log in once, then try again");
  }
  await asFirstSeen(target.email, target.publicKey);
  return { person: target.publicKey, address: target.email };
}

// Throws KeyChangedError if that isn't the key first seen for them.
export async function asFirstSeen(email: string, publicKey: string): Promise<void> {
  const key = fromBase64(publicKey);
  const pin = await checkContact(email, key);
  if (pin.kind === "changed") {
    throw new KeyChangedError({ email, publicKey, pinned: await fingerprint(pin.pinned), current: await fingerprint(key) });
  }
}

// Both keys, to compare with them. `onDone` once it's decided.
export function KeyChanged({ change, onDone }: { change: KeyChange; onDone: (trusted: boolean) => void }): JSX.Element {
  const trust = async (): Promise<void> => {
    await trustContact(change.email, fromBase64(change.publicKey), true);
    onDone(true);
  };
  return (
    <div className="block">
      <Alert>
        {change.email}'s key isn't the one first seen for them here. It may be a new device or a reset account, or someone
        between you and them. Compare fingerprints with them by another channel before trusting it.
      </Alert>
      <div className="keys-compare">
        <span className="label faint">First seen</span>
        <code className="mono fingerprint">{change.pinned}</code>
        <span className="label faint">Now</span>
        <code className="mono fingerprint">{change.current}</code>
      </div>
      <div className="form-row tight">
        <button type="button" className="btn" onClick={() => void trust()}>
          They confirmed the new one: trust it
        </button>
        <button type="button" className="btn btn-ghost" onClick={() => onDone(false)}>
          Not now
        </button>
      </div>
    </div>
  );
}

// Somebody's key, as this browser knows it: its fingerprint, and whether it's
// the key first seen for them.
export function RecipientKey({ email, publicKey }: { email: string; publicKey: string }): JSX.Element {
  const [state, setState] = useState<{ print: string; pin: PinStatus } | null>(null);

  useEffect(() => {
    const key = fromBase64(publicKey);
    void Promise.all([fingerprint(key), checkContact(email, key)]).then(([print, pin]) => setState({ print, pin }));
  }, [email, publicKey]);

  if (state === null) return <span className="faint">…</span>;
  const short = state.print.split(" ").slice(0, 2).join(" ");
  return (
    <span className="cell" title={`Fingerprint ${state.print}`}>
      <code className="mono">{short}</code>
      {state.pin.kind === "changed" ? (
        <Tag tone="err">Changed</Tag>
      ) : state.pin.kind === "known" && state.pin.verified ? (
        <Tag tone="ok">Verified</Tag>
      ) : null}
    </span>
  );
}

// --- For how long ---------------------------------------------------------------

// Unix seconds; null for right away, and for good.
export interface Limits {
  from: number | null;
  until: number | null;
}

// "same": as it was, for something that's changed.
type Duration = "same" | "forever" | "30m" | "1h" | "2h" | "8h" | "1d" | "1w" | "until";

const DURATIONS: [Duration, string][] = [
  ["forever", "Until revoked"],
  ["30m", "For 30 minutes"],
  ["1h", "For 1 hour"],
  ["2h", "For 2 hours"],
  ["8h", "For 8 hours"],
  ["1d", "For 1 day"],
  ["1w", "For 1 week"],
  ["until", "Until a set time…"],
];

const DURATION_SECONDS: Record<Exclude<Duration, "same" | "forever" | "until">, number> = {
  "30m": 30 * 60,
  "1h": 60 * 60,
  "2h": 2 * 60 * 60,
  "8h": 8 * 60 * 60,
  "1d": 24 * 60 * 60,
  "1w": 7 * 24 * 60 * 60,
};

// A <input type="datetime-local"> value (local time) as unix seconds.
function fromLocalInput(value: string): number | null {
  const millis = new Date(value).getTime();
  return Number.isNaN(millis) ? null : Math.floor(millis / 1000);
}

export interface Term {
  duration: Duration;
  until: string;
  startLater: boolean;
  startAt: string;
  // What it was, if it's changed.
  before: Limits | null;
}

export const FOR_GOOD: Term = { duration: "forever", until: "", startLater: false, startAt: "", before: null };

export const asItIs = ({ from, until }: Limits): Term => ({ ...FOR_GOOD, duration: "same", before: { from, until } });

// Throws what's wrong with it: an unreadable date must not quietly become
// "now" or "until revoked".
export function limitsOf({ duration, until, startLater, startAt, before }: Term, now: number): Limits {
  const startsAt = startLater ? fromLocalInput(startAt) : null;
  const limits = ((): Limits => {
    switch (duration) {
      case "same":
        return { from: startLater ? startsAt : (before?.from ?? null), until: before?.until ?? null };
      case "forever":
        return { from: startsAt, until: null };
      case "until":
        return { from: startsAt, until: fromLocalInput(until) };
      default:
        return { from: startsAt, until: (startsAt ?? now) + DURATION_SECONDS[duration] };
    }
  })();
  if ((startLater && startsAt === null) || (duration === "until" && limits.until === null)) {
    throw new Error("enter a valid date and time");
  }
  if (limits.until !== null && limits.until <= Math.max(limits.from ?? 0, now)) {
    throw new Error("it would be over before it starts: choose a later end");
  }
  return limits;
}

export function HowLong({ term, onChange }: { term: Term; onChange: (next: Term) => void }): JSX.Element {
  return (
    <>
      <label className="field" style={{ flex: "none", minWidth: 170 }}>
        <span className="label faint">For how long</span>
        <select
          className="select"
          value={term.duration}
          onChange={(e) => onChange({ ...term, duration: e.target.value as Duration })}
        >
          {term.before !== null && (
            <option value="same">As it is: {describeLimits({ ...term.before, once: false }) || "until revoked"}</option>
          )}
          {DURATIONS.map(([value, label]) => (
            <option key={value} value={value}>
              {label}
            </option>
          ))}
        </select>
      </label>
      {term.duration === "until" && (
        <label className="field" style={{ flex: "none", minWidth: 0 }}>
          <span className="label faint">Ends</span>
          <input
            className="input"
            type="datetime-local"
            value={term.until}
            onChange={(e) => onChange({ ...term, until: e.target.value })}
            required
          />
        </label>
      )}
    </>
  );
}

export function StartLater({ term, onChange }: { term: Term; onChange: (next: Term) => void }): JSX.Element {
  return (
    <>
      <label className="check">
        <input
          type="checkbox"
          checked={term.startLater}
          onChange={(e) => onChange({ ...term, startLater: e.target.checked })}
        />
        Start later
      </label>
      {term.startLater && (
        <input
          className="input"
          type="datetime-local"
          aria-label="Starts at"
          value={term.startAt}
          onChange={(e) => onChange({ ...term, startAt: e.target.value })}
          required
        />
      )}
    </>
  );
}
