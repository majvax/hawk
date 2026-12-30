// Whose a top fleet is: held out to somebody else, who takes it or not. Until
// they do, nothing is different. The rules are in security/fleet.ts.
import { type FormEvent, type JSX, useState } from "react";

import { formatShortTime } from "../api.js";
import { counted, listed } from "../groups.js";
import { keepsText, offerOf } from "../proposals.js";
import type { Fleet } from "../security/fleet.js";
import { type Made, newId, unixSeconds } from "../security/lists.js";
import { Alert, ConfirmButton, errorMessage } from "../ui.js";
import { KeyChanged, KeyChangedError, asFirstSeen, recipient } from "./People.js";
import { TakesAnother } from "./Proposals.js";

type Change = (kind: string, fields: [string, string][]) => Promise<Made | null>;

export function HandOver({ fleet, me, busy, onChange }: {
  fleet: Fleet;
  me: string;
  busy: boolean;
  onChange: Change;
}): JSX.Element | null {
  const [email, setEmail] = useState<string | null>(null);
  const [stays, setStays] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [keyChange, setKeyChange] = useState<KeyChangedError["change"] | null>(null);
  const now = unixSeconds();
  const mine = fleet.owner === me;
  const offer = offerOf(fleet, now);
  if (!mine && (offer === null || !fleet.permissions(me, `fleet:${fleet.id}`, now).has("access.see"))) return null;

  const close = (): void => {
    setEmail(null);
    setStays(false);
    setProblem(null);
    setKeyChange(null);
  };
  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setProblem(null);
    setKeyChange(null);
    try {
      const { person, address } = await recipient(email ?? "");
      if (person === me) throw new Error("it's yours already");
      const fields: [string, string][] = [["person", person], ["address", address], ["stays", stays ? newId() : ""]];
      if ((await onChange("offer", fields)) !== null) close();
    } catch (caught) {
      if (caught instanceof KeyChangedError) setKeyChange(caught.change);
      setProblem(errorMessage(caught));
    }
  };
  const mayStop = mine || fleet.permissions(me, `fleet:${fleet.id}`, now).has("*");

  return (
    <div className="block" role="region" aria-label="Owner">
      <span className="label">Owner</span>
      {offer !== null ? (
        <>
          <p className="prose signs">
            Offered to {offer.address}, who can take it over until {formatShortTime(fleet.ends(offer))}. Nothing is different
            until they do. Then {keepsText(mine ? "you" : fleet.ownerAddress, offer.stays !== null)}.
          </p>
          {mayStop && (
            <div className="form-row tight">
              <button type="button" className="btn" disabled={busy} onClick={() => void onChange("end-offer", [])}>
                {mine ? "Take the offer back" : "Stop it"}
              </button>
            </div>
          )}
        </>
      ) : email === null ? (
        <>
          <span className="field-hint">You own this fleet: you may do everything in it, and nobody can take that away.</span>
          <div className="form-row tight">
            <button type="button" className="btn" onClick={() => setEmail("")}>
              Hand it over…
            </button>
          </div>
        </>
      ) : (
        <form className="field" onSubmit={(event) => void submit(event)}>
          <label className="field">
            <span className="label faint">To, by email</span>
            <input
              className="input"
              type="email"
              autoFocus
              required
              placeholder="ana@example.com"
              value={email}
              onChange={(event) => setEmail(event.target.value)}
            />
          </label>
          <label className="check">
            <input type="checkbox" checked={stays} disabled={busy} onChange={(event) => setStays(event.target.checked)} />
            Stay as an administrator
          </label>
          <p className="prose signs">
            Once they take it, they own {fleet.fleets.get(fleet.id)?.name} with {counted(fleet.machines.size, "machine")}, and{" "}
            {keepsText("you", stays)}. Only they can give it back. Until then they see the whole list: its machines, its groups
            and who is in them.
          </p>
          <TakesAnother fleet={fleet} me={me} when />
          {problem !== null && <Alert>{problem}</Alert>}
          {keyChange !== null && (
            <KeyChanged
              change={keyChange}
              onDone={() => {
                setKeyChange(null);
                setProblem(null);
              }}
            />
          )}
          <div className="form-row tight">
            <button type="submit" className="btn btn-primary" disabled={busy || email.trim() === ""}>
              {busy ? "Signing…" : "Offer it"}
            </button>
            <button type="button" className="btn btn-ghost" disabled={busy} onClick={close}>
              Cancel
            </button>
          </div>
        </form>
      )}
    </div>
  );
}

// For whoever it's offered to, who may not be in it at all yet.
export function Offered({ fleet, busy, onChange }: { fleet: Fleet; busy: boolean; onChange: Change }): JSX.Element | null {
  const [problem, setProblem] = useState<string | null>(null);
  const [keyChange, setKeyChange] = useState<KeyChangedError["change"] | null>(null);
  const offer = offerOf(fleet, unixSeconds());
  if (offer === null) return null;
  const people = new Set([...fleet.groups.values()].flatMap((group) => [...group.people.keys()]));
  people.delete(offer.to);
  const inside = fleet.fleets.size - 1;
  const holds = [
    counted(fleet.machines.size, "machine"),
    ...(inside > 0 ? [counted(inside, "fleet") + " inside"] : []),
    ...(people.size > 0 ? [`${counted(people.size, "person", "people")} who ${people.size === 1 ? "has" : "have"} access`] : []),
  ];

  const take = async (): Promise<void> => {
    setProblem(null);
    try {
      // The relay says whose it is, and it could be somebody else's.
      await asFirstSeen(fleet.ownerAddress, fleet.owner);
      await onChange("take-over", []);
    } catch (caught) {
      if (caught instanceof KeyChangedError) setKeyChange(caught.change);
      setProblem(errorMessage(caught));
    }
  };

  return (
    <div className="block offered" role="region" aria-label="Offered to you">
      <span className="label">Offered to you</span>
      <p className="prose signs">
        {fleet.ownerAddress} offers you the fleet {fleet.fleets.get(fleet.id)?.name}, with {listed(holds)}. Take it over, and you
        own it: you may do everything in it, and its machines count as yours. Then{" "}
        {keepsText(fleet.ownerAddress, offer.stays !== null, "you say")}.
      </p>
      <span className="field-hint">
        Until {formatShortTime(fleet.ends(offer))}. The others keep the access they have. Machines that wait with what's new let you
        in later, or once someone there accepts it.
      </span>
      {problem !== null && <Alert>{problem}</Alert>}
      {keyChange !== null && (
        <KeyChanged
          change={keyChange}
          onDone={() => {
            setKeyChange(null);
            setProblem(null);
          }}
        />
      )}
      <div className="form-row tight">
        <ConfirmButton plain disabled={busy} confirmLabel="Confirm: it's yours then" onConfirm={() => void take()}>
          Take it over
        </ConfirmButton>
        <button type="button" className="btn btn-ghost" disabled={busy} onClick={() => void onChange("end-offer", [])}>
          No thanks
        </button>
      </div>
    </div>
  );
}
