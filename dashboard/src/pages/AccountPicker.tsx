// As which of the computer's accounts: one of those offered, or typed.
import { type JSX, useState } from "react";

import { type Account, type OfferedAccount, accountLabel, named } from "../accounts.js";

const OTHER = "other";

export function AccountPicker({
  label,
  value,
  offered,
  any,
  disabled = false,
  onChange,
}: {
  label: string;
  value: Account;
  offered: readonly OfferedAccount[];
  // One that isn't offered may be named.
  any: boolean;
  disabled?: boolean;
  onChange: (account: Account) => void;
}): JSX.Element {
  const [typed, setTyped] = useState<string | null>(null);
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
        value={typed === null ? value : OTHER}
        onChange={(event) => {
          if (event.target.value === OTHER) setTyped("");
          else {
            setTyped(null);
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
      </select>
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
