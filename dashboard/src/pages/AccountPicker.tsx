// As which of the computer's accounts: one of those offered, or typed.
import { type JSX, useState } from "react";

import { type Account, type OfferedAccount, accountLabel, nameOf, named } from "../accounts.js";
import type { SignIn } from "../signIn.js";
import { SignInForm } from "./SignInForm.js";

const OTHER = "other";
const WITH_PASSWORD = "password";

export function AccountPicker({
  label,
  value,
  offered,
  any,
  onSignIn = null,
  signInAction,
  disabled = false,
  onChange,
}: {
  label: string;
  value: Account;
  offered: readonly OfferedAccount[];
  // One that isn't offered may be named.
  any: boolean;
  // One that isn't offered may be named, with its password.
  onSignIn?: SignIn | null;
  signInAction?: string; // the button's
  disabled?: boolean;
  onChange: (account: Account) => void;
}): JSX.Element {
  const [typed, setTyped] = useState<string | null>(null);
  const [signingIn, setSigningIn] = useState(false);
  const settle = (): void => {
    const name = typed?.trim() ?? "";
    setTyped(null);
    if (name !== "") onChange(named(name));
  };
  return (
    <span className="account-picker">
      <select
        className="select"
        aria-label={label}
        disabled={disabled}
        value={typed !== null ? OTHER : signingIn && onSignIn !== null ? WITH_PASSWORD : value}
        onChange={(event) => {
          setTyped(event.target.value === OTHER ? "" : null);
          setSigningIn(event.target.value === WITH_PASSWORD);
          if (event.target.value !== OTHER && event.target.value !== WITH_PASSWORD) {
            onChange(event.target.value as Account);
          }
        }}
      >
        {offered.map(({ id }) => (
          <option key={id} value={id}>
            {accountLabel(id, offered)}
          </option>
        ))}
        {!offered.some(({ id }) => id === value) && <option value={value}>{accountLabel(value, offered)}</option>}
        {any && <option value={OTHER}>Another account…</option>}
        {onSignIn !== null && <option value={WITH_PASSWORD}>Another account, with its password…</option>}
      </select>
      {signingIn && onSignIn !== null && (
        <SignInForm
          name={nameOf(value) ?? ""}
          action={signInAction}
          onSignIn={onSignIn}
          onDone={(account) => {
            setSigningIn(false);
            onChange(account);
          }}
        />
      )}
      {typed !== null && (
        <input
          className="input"
          aria-label="Its name"
          placeholder="kim, or CORP\kim"
          autoFocus
          autoCapitalize="off"
          autoCorrect="off"
          spellCheck={false}
          value={typed}
          onChange={(event) => setTyped(event.target.value)}
          onBlur={settle}
          onKeyDown={(event) => {
            if (event.key !== "Enter") return;
            event.preventDefault(); // nor is the form around it sent
            settle();
          }}
        />
      )}
    </span>
  );
}
