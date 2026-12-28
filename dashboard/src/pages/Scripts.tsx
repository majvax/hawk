// Scripts: write one, choose the machines, and read what they all said on
// one page (docs/roadmap/023). The sending is scripts/runner.ts's, and what's
// shown of the answers scripts/results.ts's.
import { type JSX, useEffect, useMemo, useRef, useState } from "react";

import { filterMachines, tagCounts } from "../machineFilter.js";
import { type Machine, canShell } from "../protocol.js";
import { LANGUAGES, MAX_SCRIPT_BYTES, languageLabel } from "../scripts/protocol.js";
import {
  type Bucket,
  type Group,
  bucketOf,
  counts,
  group,
  lastLines,
  matching,
  nameOf,
  outcome,
  plain,
  report,
  search,
  summary,
} from "../scripts/results.js";
import type { Result, Sent } from "../scripts/runner.js";
import type { Scripts } from "../scripts/useScripts.js";
import { saveText } from "../setupFile.js";
import { Alert, ConfirmButton, Corners, Dot, Segmented, type Tone } from "../ui.js";
import { statusTone } from "./Machines.js";

const LIMITS: readonly (readonly [number, string])[] = [
  [1, "1 minute"],
  [10, "10 minutes"],
  [30, "30 minutes"],
  [60, "1 hour"],
  [240, "4 hours"],
  [1440, "24 hours"],
];

const TONES: Record<Bucket, Tone> = { failed: "err", running: "accent", done: "ok" };

// Shown of an entry before it's opened, and of an opened one's machines.
const PREVIEW_LINES = 3;
const MATCHING_LINES = 8;

const plural = (count: number, one: string): string => `${count} ${one}${count === 1 ? "" : "s"}`;

// What's about to be sent, and to whom, for a last look.
interface Draft {
  name: string;
  language: string;
  minutes: number;
  system: boolean;
  script: string;
  machines: Machine[];
}

// Why a machine can't be sent this kind of script; null if it can.
function unable(machine: Machine, { language, system }: Pick<Draft, "language" | "system">): string | null {
  if (machine.singleView) return "a share for one viewing";
  if (!machine.online) return "offline";
  const runs = machine.scripts ?? [];
  if (runs.length === 0) return "scripts are off, or its Hawk is too old";
  if (!runs.includes(language)) return `no ${languageLabel(language)}`;
  return system && machine.role !== "owner" ? "only its owner can use SYSTEM" : null;
}

export function ScriptsPage({ machines, scripts }: { machines: Machine[]; scripts: Scripts }): JSX.Element {
  const { state, runner } = scripts;
  const mine = useMemo(() => machines.filter((machine) => canShell(machine.role)), [machines]);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);
  const resultsRef = useRef<HTMLElement>(null);
  const open = state.sent.find((sent) => sent.id === openId) ?? state.sent[0] ?? null;

  const send = (order: Draft, first?: string): void => {
    const { name, language, minutes, system, script } = order;
    const targets = order.machines.map((machine) => machine.id);
    setOpenId(runner.run({ name, language, minutes, system, script, machines: targets, first }, machines));
    setDraft(null);
    // On a phone they're under everything that was just filled in.
    resultsRef.current?.scrollIntoView({ block: "start", behavior: "smooth" });
  };
  // One machine is what was clicked on; more are named first.
  const review = (order: Draft): void => (order.machines.length > 1 ? setDraft(order) : send(order));

  const again = (sent: Sent, results: Result[]): void => {
    if (sent.script === null) return;
    const targets = mine.filter(
      (machine) => results.some((result) => result.machineId === machine.id) && unable(machine, sent) === null,
    );
    if (targets.length > 0) review({ ...sent, script: sent.script, machines: targets });
  };

  return (
    <div className="scripts">
      <Composer machines={mine} onReview={review} />
      <section ref={resultsRef} className="scripts-results" aria-label="Results">
        <div className="block-head">
          <span className="label">Sent</span>
          <button type="button" className="btn btn-sm" disabled={state.looking} onClick={() => runner.lookBack(mine)}>
            {state.looking ? "Asking the machines…" : "Find earlier ones"}
          </button>
        </div>
        {state.sent.length > 1 && (
          <div className="scripts-sent">
            {state.sent.map((sent) => (
              <button
                key={sent.id}
                type="button"
                aria-current={sent.id === open?.id}
                onClick={() => {
                  setOpenId(sent.id);
                  if (sent.script === null) runner.read(sent.id);
                }}
              >
                <Dot tone={toneOf(sent.results)} />
                <span className="truncate">{sent.name}</span>
                <span className="faint num">{new Date(sent.at).toLocaleString([], { dateStyle: "short", timeStyle: "short" })}</span>
                <span className="muted">{summary(sent.results)}</span>
              </button>
            ))}
          </div>
        )}
        {open === null ? (
          <p className="empty">
            Nothing sent from here yet. Machines keep their last hundred runs: find earlier ones to read them again.
          </p>
        ) : (
          <Results
            key={open.id}
            sent={open}
            machines={mine}
            onStop={() => runner.stop(open.id)}
            onRest={() => runner.runRest(open.id, machines)}
            onAgain={(results) => again(open, results)}
            onRead={() => runner.read(open.id)}
          />
        )}
      </section>
      {draft !== null && <Review draft={draft} onSend={(first) => send(draft, first)} onCancel={() => setDraft(null)} />}
    </div>
  );
}

function toneOf(results: readonly Result[]): Tone {
  const { failed, running, done } = counts(results);
  if (running > 0) return "accent";
  if (failed > 0) return "err";
  return done > 0 ? "ok" : "idle";
}

function Composer({ machines, onReview }: { machines: Machine[]; onReview: (draft: Draft) => void }): JSX.Element {
  const [name, setName] = useState("");
  const [script, setScript] = useState("");
  const [minutes, setMinutes] = useState(10);
  const [asSystem, setAsSystem] = useState(false);
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [chosen, setChosen] = useState<string | null>(null);
  const [text, setText] = useState("");
  const [tag, setTag] = useState<string | null>(null);

  const offered = LANGUAGES.filter(({ id }) => machines.some((machine) => machine.scripts?.includes(id)));
  const kind = offered.find(({ id }) => id === chosen) ?? offered[0] ?? LANGUAGES[0];
  const language = kind?.id ?? "shell";
  const system = asSystem && language !== "shell";
  const tags = tagCounts(machines);
  const shown = filterMachines(machines, { text, tags: tag === null ? [] : [tag] });
  const able = shown.filter((machine) => unable(machine, { language, system }) === null);
  // Only what can still be sent to: one may have gone offline since.
  const targets = machines.filter((machine) => picked.has(machine.id) && unable(machine, { language, system }) === null);
  const size = useMemo(() => new TextEncoder().encode(script).length, [script]);

  const pick = (ids: string[], on: boolean): void =>
    setPicked((before) => {
      const after = new Set(before);
      for (const id of ids) {
        if (on) after.add(id);
        else after.delete(id);
      }
      return after;
    });
  const allPicked = able.length > 0 && able.every((machine) => picked.has(machine.id));

  return (
    <form
      className="scripts-composer"
      aria-label="New script"
      onSubmit={(event) => {
        event.preventDefault();
        const title = name.trim() === "" ? nameOf(script) : name.trim();
        onReview({ name: title, language, minutes, system, script: script.replace(/\r\n?/g, "\n"), machines: targets });
      }}
    >
      <div className="field">
        <span className="label">Script</span>
        {offered.length > 1 && (
          <Segmented
            small
            label="Kind of script"
            options={offered.map(({ id, label }) => [id, label] as const)}
            value={language}
            onChange={setChosen}
          />
        )}
        <textarea
          className="input mono"
          aria-label="Script"
          rows={12}
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          value={script}
          onChange={(event) => setScript(event.target.value)}
          placeholder={language === "shell" ? "df -h /" : language === "cmd" ? "ipconfig /all" : "Get-PSDrive C"}
        />
        <span className="field-hint">{kind?.hint}. It gets no input: nothing can be typed while it runs.</span>
      </div>
      <div className="form-row">
        <label className="field">
          <span className="label">Name</span>
          <input
            className="input"
            maxLength={80}
            value={name}
            placeholder={script.trim() === "" ? "Optional" : nameOf(script)}
            onChange={(event) => setName(event.target.value)}
          />
        </label>
        <label className="field">
          <span className="label">Stop it after</span>
          <select className="select" value={minutes} onChange={(event) => setMinutes(Number(event.target.value))}>
            {LIMITS.map(([value, label]) => (
              <option key={value} value={value}>
                {label}
              </option>
            ))}
          </select>
        </label>
      </div>
      {language !== "shell" && (
        <label className="field">
          <span className="label">Run it as</span>
          <select
            className="select"
            value={system ? "system" : "user"}
            onChange={(event) => setAsSystem(event.target.value === "system")}
          >
            <option value="user">Whoever is signed in</option>
            <option value="system">SYSTEM, on your own PCs that allow it</option>
          </select>
        </label>
      )}

      <div className="field">
        <div className="block-head">
          <span className="label">Machines</span>
          <button
            type="button"
            className="btn btn-sm"
            disabled={able.length === 0}
            onClick={() => pick(able.map((machine) => machine.id), !allPicked)}
          >
            {allPicked ? "None of these" : `All ${able.length} of these`}
          </button>
        </div>
        {machines.length > 6 && (
          <input
            className="input"
            type="search"
            aria-label="Find machines"
            placeholder="Find machines"
            value={text}
            onChange={(event) => setText(event.target.value)}
          />
        )}
        {tags.length > 0 && (
          <div className="chips" role="group" aria-label="Tags">
            {tags.map(({ tag: label, count }) => (
              <button
                key={label}
                type="button"
                className="chip"
                aria-pressed={tag === label}
                onClick={() => setTag(tag === label ? null : label)}
              >
                {label} {count}
              </button>
            ))}
          </div>
        )}
        <div className="scripts-machines">
          {shown.map((machine) => {
            const why = unable(machine, { language, system });
            return (
              <label key={machine.id} className={why === null ? "check" : "check off"}>
                <input
                  type="checkbox"
                  disabled={why !== null}
                  checked={why === null && picked.has(machine.id)}
                  onChange={(event) => pick([machine.id], event.target.checked)}
                />
                <Dot tone={statusTone(machine)} />
                <span className="truncate">{machine.name}</span>
                {why !== null && <span className="faint">{why}</span>}
              </label>
            );
          })}
          {shown.length === 0 && <p className="faint">No machine matches.</p>}
        </div>
      </div>
      {size > MAX_SCRIPT_BYTES && <Alert>The script is {Math.ceil(size / 1024)} KB, and can be 64 KB at most.</Alert>}
      <button
        type="submit"
        className="btn btn-primary"
        disabled={targets.length === 0 || script.trim() === "" || size > MAX_SCRIPT_BYTES}
      >
        {targets.length === 0
          ? "Choose machines to run it on"
          : targets.length === 1
            ? `Run on ${targets[0]?.name}`
            : `Run on ${targets.length} machines…`}
      </button>
    </form>
  );
}

// The machines by name, never only how many: most harm comes from an honest
// script sent to the wrong ones.
function Review({
  draft,
  onSend,
  onCancel,
}: {
  draft: Draft;
  onSend: (first?: string) => void;
  onCancel: () => void;
}): JSX.Element {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [first, setFirst] = useState(draft.machines[0]?.id ?? "");
  useEffect(() => dialogRef.current?.showModal(), []);
  return (
    <dialog
      ref={dialogRef}
      className="dialog"
      onCancel={(event) => {
        event.preventDefault();
        onCancel();
      }}
    >
      <div className="auth-panel scripts-review">
        <Corners />
        <h1>Run on {draft.machines.length} machines?</h1>
        <p className="prose">
          <strong>{draft.name}</strong> will run{draft.system && " as SYSTEM"} on each of these:
        </p>
        <ul>
          {draft.machines.map((machine) => (
            <li key={machine.id}>
              <Dot tone={statusTone(machine)} />
              {machine.name}
              {machine.role !== "owner" && <span className="faint truncate">{machine.ownerEmail}</span>}
            </li>
          ))}
        </ul>
        <div className="form-row">
          <label className="field">
            <span className="label">Try it on one first</span>
            <select className="select" value={first} onChange={(event) => setFirst(event.target.value)}>
              {draft.machines.map((machine) => (
                <option key={machine.id} value={machine.id}>
                  {machine.name}
                </option>
              ))}
            </select>
          </label>
          <button type="button" className="btn btn-primary" autoFocus onClick={() => onSend(first)}>
            Try it there
          </button>
        </div>
        <div className="form-row tight">
          <button type="button" className="btn" onClick={() => onSend()}>
            Run on all {draft.machines.length} now
          </button>
          <button type="button" className="btn btn-ghost" onClick={onCancel}>
            Cancel
          </button>
        </div>
      </div>
    </dialog>
  );
}

function Results({
  sent,
  machines,
  onStop,
  onRest,
  onAgain,
  onRead,
}: {
  sent: Sent;
  machines: Machine[];
  onStop: () => void;
  onRest: () => void;
  onAgain: (results: Result[]) => void;
  onRead: () => void;
}): JSX.Element {
  const [text, setText] = useState("");
  const { results } = sent;
  const found = useMemo(() => search(results, text), [results, text]);
  const groups = useMemo(() => group(found), [found]);
  const count = counts(results);
  const failed = results.filter((result) => bucketOf(result) === "failed");
  const waiting = sent.rest.map((id) => machines.find((machine) => machine.id === id)?.name ?? "a machine that's gone");
  const unread = results.some((result) => !result.loaded);

  return (
    <>
      <div className="scripts-head">
        <div className="pane-title">
          <h1 className="truncate">{sent.name}</h1>
          <span className="sub">
            {languageLabel(sent.language)}
            {sent.system && " as SYSTEM"} · {new Date(sent.at).toLocaleString()}
            {!sent.mine && " · sent by someone it's shared with"}
          </span>
        </div>
        <div className="pane-actions">
          {count.running > 0 && (
            <ConfirmButton small confirmLabel={`Stop on ${plural(count.running, "machine")}?`} onConfirm={onStop}>
              Stop
            </ConfirmButton>
          )}
          {failed.length > 0 && sent.script !== null && (
            <button type="button" className="btn btn-sm" onClick={() => onAgain(failed)}>
              Send again to the {failed.length === 1 ? "one" : failed.length} that failed
            </button>
          )}
          <button
            type="button"
            className="btn btn-sm"
            disabled={results.length === 0}
            onClick={() => saveText(`${fileName(sent)}.txt`, report(sent), "text/plain")}
          >
            Save as a file
          </button>
        </div>
      </div>

      <div className="scripts-counts" role="status">
        {(["failed", "running", "done"] as const).map((bucket) => (
          <span key={bucket} className={count[bucket] === 0 ? "faint" : undefined}>
            <Dot tone={count[bucket] === 0 ? "idle" : TONES[bucket]} />
            <b className="num">{count[bucket]}</b> {bucket}
          </span>
        ))}
        {results.length > 1 && (
          <input
            className="input"
            type="search"
            aria-label="Search the output"
            placeholder="Search the output"
            value={text}
            onChange={(event) => setText(event.target.value)}
          />
        )}
      </div>

      {waiting.length > 0 && (
        <div className="scripts-rest">
          <span>
            Not sent yet to <b>{waiting.join(", ")}</b>.
          </span>
          <ConfirmButton small confirmLabel={`Run on ${plural(waiting.length, "machine")}?`} onConfirm={onRest}>
            {`Run on the other ${waiting.length === 1 ? "one" : waiting.length}`}
          </ConfirmButton>
        </div>
      )}
      {unread && (
        <div className="scripts-rest">
          <span>Some of the output is still on the machines.</span>
          <button type="button" className="btn btn-sm" onClick={onRead}>
            Read it
          </button>
        </div>
      )}

      <div className="scripts-groups">
        {groups.map((entry) => (
          <GroupEntry key={entry.results[0]?.machineId ?? entry.key} entry={entry} search={text} />
        ))}
        {groups.length === 0 && results.length > 0 && <p className="empty">Nothing in any output matches.</p>}
      </div>
    </>
  );
}

const fileName = (sent: Sent): string =>
  `${sent.name.replace(/[^\p{L}\p{N}._-]+/gu, "-").replace(/^[-.]+|[-.]+$/g, "") || "script"}-${new Date(sent.at).toISOString().slice(0, 10)}`;

function took(result: Result): string | null {
  if (result.started === null || result.ended === null) return null;
  const seconds = (result.ended - result.started) / 1000;
  if (seconds < 10) return `${Math.max(0, seconds).toFixed(1)} s`;
  return seconds < 90 ? `${Math.round(seconds)} s` : `${Math.round(seconds / 60)} min`;
}

// Machines that said the same: what one said, and all of each once opened.
function GroupEntry({ entry, search: text }: { entry: Group; search: string }): JSX.Element {
  const { results, bucket, title } = entry;
  const [open, setOpen] = useState(false);
  const [first] = results;
  if (first === undefined) return <></>;
  const single = results.length === 1;
  // A few going at once each show their own.
  const apart = bucket === "running" && !single;
  const found = text.trim() === "" ? [] : matching(first.output, text);
  const { lines, more } = lastLines(first.output, PREVIEW_LINES);
  const preview = found.length > 0 ? found.slice(0, MATCHING_LINES) : lines;
  const silent = first.loaded && first.phase !== "refused" && bucket !== "running" && lines.length === 0;

  return (
    <section className={`scripts-group tone-${TONES[bucket]}`}>
      <button type="button" className="scripts-group-head" aria-expanded={open} onClick={() => setOpen(!open)}>
        <Dot tone={TONES[bucket]} />
        <b>{title}</b>
        <span className="scripts-names">{results.map((result) => result.machine).join(", ")}</span>
        <span className="faint num">{single ? took(first) : plural(results.length, "machine")}</span>
        <span className="faint" aria-hidden>
          {open ? "–" : "+"}
        </span>
      </button>
      {first.message !== null && <p className="scripts-why">{first.message}</p>}
      {!open && !apart && preview.length > 0 && (
        <pre className="scripts-output">
          {found.length === 0 && (more > 0 || first.cut) && <span className="faint">…{"\n"}</span>}
          {preview.join("\n")}
          {found.length > MATCHING_LINES && <span className="faint">{`\n${found.length - MATCHING_LINES} more`}</span>}
        </pre>
      )}
      {!open && silent && <p className="scripts-why">It printed nothing.</p>}
      {open &&
        results.map((result) => (
          <div key={result.machineId} className="scripts-machine">
            {!single && (
              <div className="scripts-machine-head">
                <b>{result.machine}</b>
                <span className="faint">{[outcome(result), took(result)].filter(Boolean).join(", ")}</span>
              </div>
            )}
            <WholeOutput result={result} />
          </div>
        ))}
    </section>
  );
}

function WholeOutput({ result }: { result: Result }): JSX.Element {
  const output = useMemo(() => plain(result.output), [result.output]);
  const box = useRef<HTMLPreElement>(null);
  // Follows what's still coming, unless they've scrolled up to read.
  const following = useRef(true);
  useEffect(() => {
    if (box.current !== null && following.current) box.current.scrollTop = box.current.scrollHeight;
  }, [output]);
  if (output.trim() === "") return <p className="scripts-why">{result.loaded ? "Nothing printed." : "Not read yet."}</p>;
  return (
    <pre
      ref={box}
      className="scripts-output whole"
      tabIndex={0}
      onScroll={({ currentTarget: at }) => {
        following.current = at.scrollHeight - at.scrollTop - at.clientHeight < 24;
      }}
    >
      {result.cut && <span className="faint">The start wasn't kept.{"\n"}</span>}
      {output}
    </pre>
  );
}
