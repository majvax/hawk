// What someone may do on a machine: one of a few ready-made sets, in plain
// words; or a tick for each thing, and for what's done as one of the computer's
// accounts, one for each account.
import { type JSX, useId, useState } from "react";

import {
  type Permission,
  type Section,
  accountSections,
  accountsIn,
  implied,
  nameProblem,
  sectionsFor,
  setsFor,
  ticked,
  withoutAccount,
} from "../permissions.js";
import { nameOf } from "../accounts.js";
import type { Feature } from "../protocol.js";
import { Permissions } from "../security/fleet.js";

export function PermissionPicker({
  value,
  onChange,
  fits,
  most,
  wide = false,
}: {
  value: readonly string[];
  onChange: (next: string[]) => void;
  // Whether the machine has a part: what's about the others isn't shown.
  fits: (feature: Feature) => boolean;
  // What whoever gives it has: nobody gives more. Everything, if left out.
  most?: Permissions | undefined;
  // For a fleet, and not one machine.
  wide?: boolean;
}): JSX.Element {
  const has = new Permissions(new Set(value));
  const [added, setAdded] = useState<string[]>([]); // with nothing ticked yet, perhaps
  const [name, setName] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const names = [...new Set([...accountsIn(value), ...added])].sort();
  const accounts = accountSections(names, fits);
  const isSet = (permissions: string[]): boolean =>
    permissions.length === value.length && permissions.every((permission) => value.includes(permission));
  const radios = useId();
  const sets = setsFor(fits);
  const set = sets.find(({ permissions }) => isSet(permissions));
  // Asked for, while it's still what a set has, or nothing.
  const [own, setOwn] = useState(false);
  const custom = own || (set === undefined && value.length > 0);

  const add = (): void => {
    const wanted = name.trim();
    if (wanted === "") return;
    const wrong = nameProblem(wanted);
    setProblem(wrong);
    if (wrong !== null) return;
    setAdded([...added, wanted]);
    setName("");
  };

  const ticksOf = ({ ticks }: Section): JSX.Element[] =>
    ticks.map(({ id, label, hint }) => (
      <label key={id} className="check permission">
        <input
          type="checkbox"
          checked={has.has(id)}
          // It's in "any account" then, and goes with that.
          disabled={implied(value, id) || (most?.has(id) === false && !has.has(id))}
          onChange={(event) => onChange(ticked(value, id as Permission, event.target.checked))}
        />
        <span>
          {label}
          {hint !== undefined && <span className="field-hint">{hint}</span>}
        </span>
      </label>
    ));

  const ticks = (): JSX.Element => (
    <>
      <div className="permission-sections">
        {sectionsFor(fits, wide).map((section) => (
          <fieldset key={section.name}>
            <legend className="label faint">{section.name}</legend>
            {ticksOf(section)}
          </fieldset>
        ))}
      </div>
      {accounts.length > 0 && (
        <>
          <div className="permission-accounts">
            <span className="label">As the computer's accounts</span>
            <span className="field-hint">
              Terminals, scripts and files are always somebody's on the machine. On a server, where nobody is signed in, name
              the account.
            </span>
          </div>
          <div className="permission-sections">
            {accounts.map((section) => {
              const theirs = nameOf(section.whose);
              return (
                <fieldset key={section.whose}>
                  <legend className="label faint">{section.name}</legend>
                  <span className="field-hint">{section.hint}</span>
                  {ticksOf(section)}
                  {theirs !== null && (
                    <button
                      type="button"
                      className="btn btn-sm btn-ghost permission-remove"
                      onClick={() => {
                        setAdded(added.filter((one) => one !== theirs));
                        onChange(withoutAccount(value, theirs));
                      }}
                    >
                      Remove {theirs}
                    </button>
                  )}
                </fieldset>
              );
            })}
          </div>
          <div className="permission-add">
            <input
              className="input"
              aria-label="Another of the computer's accounts"
              placeholder="Another account: kim, or CORP\kim"
              autoCapitalize="off"
              autoCorrect="off"
              spellCheck={false}
              maxLength={200}
              value={name}
              onChange={(event) => {
                setName(event.target.value);
                setProblem(null);
              }}
              onKeyDown={(event) => {
                if (event.key !== "Enter") return;
                event.preventDefault(); // it isn't the share that's being sent
                add();
              }}
            />
            <button type="button" className="btn btn-sm" disabled={name.trim() === ""} onClick={add}>
              Add
            </button>
          </div>
          {problem !== null && <span className="warn">{problem}</span>}
        </>
      )}
    </>
  );

  return (
    <div className="permissions">
      <div className="levels" role="radiogroup" aria-label="What they may do">
        {sets.map(({ name, hint, permissions }) => {
          const tooMuch = most?.includes(new Permissions(new Set(permissions))) === false;
          return (
            <label key={name} className={tooMuch ? "level off" : "level"} title={tooMuch ? "That's more than you have yourself" : undefined}>
              <input
                type="radio"
                name={radios}
                checked={!custom && set?.name === name}
                disabled={tooMuch}
                onChange={() => {
                  setOwn(false);
                  onChange(permissions);
                }}
              />
              <span>
                <span className="level-name">{name}</span>
                <span className="field-hint">{hint}</span>
              </span>
            </label>
          );
        })}
        <label className="level">
          <input type="radio" name={radios} checked={custom} onChange={() => setOwn(true)} />
          <span>
            <span className="level-name">Custom</span>
            <span className="field-hint">Choose each thing, and as which of the computer's accounts</span>
          </span>
        </label>
      </div>
      {custom && ticks()}
    </div>
  );
}
