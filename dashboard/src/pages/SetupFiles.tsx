// Setup files for many machines: each has an enrolment key that adds machines
// to this fleet and does nothing else. The list says which there are
// (security/fleet.ts); what's in a file is shown once, where it's made.
import { type FormEvent, type JSX, useState } from "react";

import { fleetSetup, formatTime, getRecommended } from "../api.js";
import { counted } from "../groups.js";
import { addressOf } from "../proposals.js";
import { PROFILES, type Profile, ownOf } from "../recommended.js";
import { docsUrl, relayHost } from "../relay.js";
import type { Fleet, Key } from "../security/fleet.js";
import { type Made, addKey, change, unixSeconds } from "../security/lists.js";
import type { Identity } from "../security/keys.js";
import { saveText, setupFile } from "../setupFile.js";
import { Alert, CodeBlock, ConfirmButton, Segmented, Tag, errorMessage } from "../ui.js";
import { ProfilePicker } from "./ProfilePicker.js";
import { TakesAnother } from "./Proposals.js";

const DAY = 24 * 3600;
const HOW_LONG: [string, string][] = [
  [String(DAY), "a day"],
  [String(7 * DAY), "a week"],
  [String(30 * DAY), "30 days"],
  [String(90 * DAY), "90 days"],
  [String(365 * DAY), "a year"],
];

type Later = "auto" | "wait" | "machine";
const LATER: [Later, string, string][] = [
  ["auto", "At once", "You, and whoever may change this fleet's settings, can turn them on for all of these machines."],
  ["wait", "A day later", "The same, but it counts a day later: time to stop it if it wasn't one of you."],
  ["machine", "Never", "Somebody has to turn them on at each computer."],
];

interface Form {
  name: string;
  machines: string;
  seconds: string;
  profile: Profile;
  // Not chosen for anyone: it can't be widened later without going to each.
  later: Later | null;
}

const EMPTY: Form = { name: "", machines: "", seconds: String(30 * DAY), profile: PROFILES[0]!, later: null };

interface File {
  name: string;
  text: string;
  key: string;
  machines: number;
  until: number;
  made: Made;
}

export function SetupFiles({
  fleet,
  id,
  identity,
  me,
  busy: elsewhere,
  onChanged,
}: {
  fleet: Fleet;
  id: string;
  identity: Identity;
  me: string;
  busy: boolean;
  onChanged: () => Promise<void>;
}): JSX.Element {
  const [form, setForm] = useState<Form | null>(null);
  const [file, setFile] = useState<File | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [working, setWorking] = useState(false);
  const busy = elsewhere || working;
  const now = unixSeconds();
  const name = fleet.fleets.get(id)?.name ?? "";
  const keys = [...fleet.keys].filter(([, key]) => key.into === id).sort(([, a], [, b]) => b.until - a.until);

  const run = async (action: () => Promise<void>): Promise<void> => {
    setError(null);
    setWorking(true);
    try {
      await action();
      await onChanged();
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setWorking(false);
    }
  };

  const make = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    if (form === null || form.later === null) return;
    const { later, profile } = form;
    const [machines, until] = [Number(form.machines), unixSeconds() + Number(form.seconds)];
    await run(async () => {
      const { relayPin } = await fleetSetup(fleet.id);
      const own = ownOf(profile, await getRecommended());
      const { text: code, made } = await addKey(identity, { fleet: fleet.id, into: id }, { name: form.name.trim(), machines, until });
      const written = setupFile({ code, expiresAt: until, relayPin }, relayHost(), { ...own, "remote.loosen": later });
      setFile({ ...written, key: form.name.trim(), machines, until, made });
      setForm(null);
    });
  };

  return (
    <div className="block" role="region" aria-label="Setup files for many machines">
      <div className="block-head">
        <span className="label">Setup files for many machines</span>
        <span className="num faint">{keys.length}</span>
        {form === null && file === null && (
          <button type="button" className="btn btn-sm" style={{ marginLeft: "auto" }} disabled={busy} onClick={() => setForm(EMPTY)}>
            New file
          </button>
        )}
      </div>
      {error !== null && <Alert>{error}</Alert>}

      {form !== null && (
        <form className="field" onSubmit={(event) => void make(event)}>
          <div className="form-row">
            <label className="field">
              <span className="label faint">Name</span>
              <input
                className="input"
                autoFocus
                required
                maxLength={60}
                placeholder="Laptops, January"
                value={form.name}
                onChange={(event) => setForm({ ...form, name: event.target.value })}
              />
            </label>
            <label className="field">
              <span className="label faint">Machines, at most</span>
              <input
                className="input"
                type="number"
                required
                min={1}
                max={100_000}
                placeholder="500"
                value={form.machines}
                onChange={(event) => setForm({ ...form, machines: event.target.value })}
              />
            </label>
            <label className="field">
              <span className="label faint">Works for</span>
              <select className="select" value={form.seconds} onChange={(event) => setForm({ ...form, seconds: event.target.value })}>
                {HOW_LONG.map(([seconds, text]) => (
                  <option key={seconds} value={seconds}>
                    {text}
                  </option>
                ))}
              </select>
            </label>
          </div>
          <div className="field">
            <span className="label faint">What they're for</span>
            <ProfilePicker value={form.profile.name} onPick={(profile) => profile !== undefined && setForm({ ...form, profile })} />
          </div>
          <div className="field">
            <span className="label faint">Turning on terminals, files and the rest later, for all of them from here</span>
            <Segmented
              label="Turning on terminals, files and the rest later"
              options={LATER.map(([value, text]) => [value, text] as const)}
              value={(form.later ?? "") as Later}
              onChange={(later) => setForm({ ...form, later })}
            />
            <span className="field-hint">
              {LATER.find(([value]) => value === form.later)?.[2] ??
                "What's off at the start can be turned on later. Choose now: with “Never”, changing it later means going to each computer."}
            </span>
          </div>
          <p className="prose signs">
            Whoever has the file can add a machine to {name}, and see from there who is in the fleet. It can't be used to see or
            control the others.
          </p>
          <TakesAnother fleet={fleet} me={me} when />
          <div className="form-row tight">
            <button
              type="submit"
              className="btn btn-primary"
              disabled={busy || form.name.trim() === "" || form.later === null || !(Number(form.machines) >= 1)}
            >
              {busy ? "Signing…" : "Make the file"}
            </button>
            <button type="button" className="btn btn-ghost" disabled={busy} onClick={() => setForm(null)}>
              Cancel
            </button>
          </div>
        </form>
      )}

      {file !== null && (
        <div className="enroll" role="region" aria-label="The setup file" style={{ margin: 0 }}>
          <div className="block-head">
            <h2 style={{ flex: 1 }}>“{file.key}” is ready</h2>
            <a className="btn btn-ghost btn-sm" href={docsUrl("/docs/machine#many-machines")} target="_blank" rel="noopener">
              Setup guide
            </a>
            <button type="button" className="btn btn-sm" onClick={() => setFile(null)}>
              Done
            </button>
          </div>
          {file.made === "proposed" && <Alert>It works once somebody else agrees to it.</Alert>}
          <ol className="steps">
            <li>
              <span>
                Save it now: it can't be shown again. It adds up to {counted(file.machines, "machine")} until{" "}
                <span className="num">{formatTime(file.until)}</span>. Keep it where only those who set up computers can read
                it, and stop it below when they're done.
              </span>
              <button type="button" className="btn btn-primary" onClick={() => saveText(file.name, file.text, "application/json")}>
                Save the setup file
              </button>
            </li>
            <li>
              <span>
                On each computer, with the file in the same folder, as an administrator. Running it again changes nothing on
                one that's in the fleet already.
              </span>
              <CodeBlock value={`hawk-setup install agent --setup-file ${file.name}`} />
              <span className="field-hint">On Linux:</span>
              <CodeBlock value={`sudo ./hawk-setup install agent --setup-file ${file.name}`} />
            </li>
            <li>
              <span>They show up in {name} by themselves, with nothing to approve.</span>
              <span />
            </li>
          </ol>
        </div>
      )}

      <div className="table-wrap">
        <table className="table">
          <tbody>
            {keys.length === 0 && form === null && (
              <tr>
                <td className="muted">None. One file adds many machines, for a deployment tool or an image.</td>
              </tr>
            )}
            {keys.map(([key, one]) => (
              <tr key={key}>
                <td>
                  <span className="cell">
                    <span className="truncate">{one.name}</span>
                    {!fleet.works(one, now) && <Tag tone="warn">{whyNot(one, now)}</Tag>}
                  </span>
                </td>
                <td className="num muted">
                  {one.used} of {counted(one.machines, "machine")}
                </td>
                <td className="muted">
                  Until {formatTime(one.until)}
                </td>
                <td className="muted">{one.by === me ? "You" : addressOf(fleet, one.by)}</td>
                <td className="actions">
                  <ConfirmButton
                    small
                    disabled={busy}
                    confirmLabel={fleet.works(one, now) ? `Stop ${one.name}?` : `Remove ${one.name}?`}
                    onConfirm={() => void run(async () => void (await change(identity, fleet.id, "remove-key", [["id", key]])))}
                  >
                    {fleet.works(one, now) ? "Stop" : "Remove"}
                  </ConfirmButton>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {keys.some(([, one]) => fleet.works(one, now)) && (
        <span className="field-hint">Stopping one leaves the machines it added where they are.</span>
      )}
    </div>
  );
}

const whyNot = (key: Key, now: number): string =>
  key.used >= key.machines ? "Used up" : key.until <= now ? "Over" : "Its maker may no longer add machines";
