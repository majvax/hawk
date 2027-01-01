// Scripts: write one, choose the machines, and read what they all said on
// one page (docs/roadmap/023). The sending is scripts/runner.ts's, and what's
// shown of the answers scripts/results.ts's.
import { type JSX, useEffect, useMemo, useRef, useState } from "react";

import { type Account, asWhom, named, systemName } from "../accounts.js";
import { filterMachines, tagCounts } from "../machineFilter.js";
import { accountsIn, may, mayAs, mayRunScripts, mayWithPassword, takesPassword } from "../permissions.js";
import type { Machine } from "../protocol.js";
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
import { EVERY_NIGHT, type ScheduleGroup, type When, describeWhen } from "../scripts/schedules.js";
import type { Saved, Terms } from "../scripts/saved.js";
import type { SavedScripts } from "../scripts/useSaved.js";
import type { Scripts } from "../scripts/useScripts.js";
import { saveText } from "../setupFile.js";
import { Alert, ConfirmButton, Corners, Dot, Segmented, type Tone, errorMessage } from "../ui.js";
import { statusTone } from "./machineText.js";
import { SavedList } from "./Saved.js";
import { ScheduleList, WhenPicker } from "./Schedules.js";
import { AccountPicker } from "./AccountPicker.js";

const LIMITS: readonly (readonly [number, string])[] = [
  [1, "1 minute"],
  [10, "10 minutes"],
  [30, "30 minutes"],
  [60, "1 hour"],
  [240, "4 hours"],
  [1440, "24 hours"],
];

const DAY = 24 * 60 * 60;
// How long one waits for a machine that's off, in seconds.
const WAITS: readonly (readonly [number, string])[] = [
  [DAY, "a day"],
  [3 * DAY, "3 days"],
  [7 * DAY, "a week"],
];
const waitLabel = (wait: number): string => WAITS.find(([value]) => value === wait)?.[1] ?? "a day";

const TONES: Record<Bucket, Tone> = { failed: "err", running: "accent", waiting: "warn", done: "ok" };

// Shown of an entry before it's opened, and of an opened one's machines.
const PREVIEW_LINES = 3;
const MATCHING_LINES = 8;

// Whether a machine that's back has its script: soon, then less often.
const ASK_AGAIN_MS = 1500;
const ASK_AGAIN_MAX_MS = 30_000;

const plural = (count: number, one: string, more = `${one}s`): string => `${count} ${count === 1 ? one : more}`;

// What's about to be sent, and to whom, for a last look.
interface Draft extends Terms {
  machines: Machine[];
  wait: number; // for those that are off
  password?: string; // the account's, for those that take it
  plan?: Plan;
}

// For one that's to run by itself.
interface Plan {
  when: When;
  catchUp: boolean;
  id?: string; // of the one it replaces
  paused?: boolean; // and whether that was
  remove: Machine[]; // which have that one, and shouldn't any more
}

// A schedule being changed.
interface Editing extends Terms {
  id: string;
  when: When;
  catchUp: boolean;
  paused: boolean;
  machines: string[];
}

// Why a machine can't be sent this kind of script; null if it can. `takes`
// is what each can be left while it's off.
function unable(
  machine: Machine,
  takes: ReadonlyMap<string, string[]>,
  { language, account, password, scheduled = false }: Pick<Draft, "language" | "account" | "password"> & { scheduled?: boolean },
): string | null {
  if (machine.singleView) return "a share for one viewing";
  const left = takes.get(machine.id) ?? [];
  if (!machine.online && (scheduled || left.length === 0 || !may(machine, "scripts.wait"))) return "offline";
  const runs = machine.online ? (machine.scripts ?? []) : left;
  if (runs.length === 0) return "scripts are off, or its Hawk is too old";
  if (!runs.includes(language)) return `no ${languageLabel(language)}`;
  if (scheduled && !may(machine, "scripts.schedule")) return "you may not schedule on it";
  if (takesPassword(machine, "scripts.run", account)) {
    if (scheduled) return "it takes the password each time, so no schedules";
    if (!machine.online) return "off, and it takes the password";
    return password === undefined ? "it takes the password" : null;
  }
  if (mayAs(machine, "scripts.run", account)) return null;
  return account === "user" ? "you may only use other accounts" : `you may not run them${asWhom(account, language)}`;
}

type View = "sent" | "schedules" | "saved";

export function ScriptsPage({
  machines,
  scripts,
  saved,
  visible,
}: {
  machines: Machine[];
  scripts: Scripts;
  saved: SavedScripts;
  visible: boolean;
}): JSX.Element {
  const { state, runner, takes } = scripts;
  const mine = useMemo(() => machines.filter(mayRunScripts), [machines]);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);
  const [chosen, setTab] = useState<View>("sent");
  const tab = chosen === "saved" && saved.status === "unsupported" ? "sent" : chosen;
  const [editing, setEditing] = useState<Editing | null>(null);
  const [made, setMade] = useState(0); // a schedule made or changed starts a new form
  const [used, setUsed] = useState<Saved | null>(null); // the saved one that was last put in the form
  const [problem, setProblem] = useState<string | null>(null);
  const composerRef = useRef<HTMLDivElement>(null);
  const resultsRef = useRef<HTMLElement>(null);
  const open = state.sent.find((sent) => sent.id === openId) ?? state.sent[0] ?? null;

  // Again each time: another device may have saved one.
  const { load, status: savedStatus } = saved;
  useEffect(() => {
    if (visible && (tab === "saved" || savedStatus === "loading")) void load();
    // Not when the status changes: it does so each time.
  }, [visible, tab, load]);

  // How it went on machines that are off now. Again when one goes: it may
  // have been done by then.
  const { loadCopies } = scripts;
  const [copiesProblem, setCopiesProblem] = useState<string | null>(null);
  const away = state.sent.flatMap(({ results }) => results).filter((result) => result.away).length;
  const ids = mine.map(({ id }) => id).join(" ");
  const findCopies = async (): Promise<void> => {
    try {
      await loadCopies(mine);
      setCopiesProblem(null);
    } catch (error) {
      setCopiesProblem(`What the relay has of earlier ones couldn't be read: ${errorMessage(error)}`);
    }
  };
  useEffect(() => {
    if (visible && savedStatus === "ready") void findCopies();
    // `ids` for the machines: they're another list each time.
  }, [visible, savedStatus, away, ids]);

  // What waits for machines that are off, and which can be left any. Again
  // when one comes or goes, and for as long as one is to say how it went.
  const { loadWaiting } = scripts;
  const [waitingProblem, setWaitingProblem] = useState<string | null>(null);
  const there = mine.filter((machine) => machine.online).map(({ id }) => id);
  const online = there.join(" ");
  const findWaiting = async (): Promise<void> => {
    try {
      await loadWaiting(mine);
      setWaitingProblem(null);
    } catch (error) {
      setWaitingProblem(`What waits for machines that are off couldn't be read: ${errorMessage(error)}`);
    }
  };
  useEffect(() => {
    if (visible && savedStatus !== "loading") void findWaiting();
  }, [visible, savedStatus, online, ids]);
  const unheard = state.sent
    .flatMap(({ results }) => results)
    .some(({ phase, machineId }) => phase === "taken" || (phase === "left" && there.includes(machineId)));
  useEffect(() => {
    if (!visible || !unheard) return;
    let delay = ASK_AGAIN_MS;
    const again = (): void => {
      void findWaiting();
      if (savedStatus === "ready") void findCopies();
      delay = Math.min(ASK_AGAIN_MAX_MS, delay * 1.5);
      timer = window.setTimeout(again, delay);
    };
    let timer = window.setTimeout(again, delay);
    return () => window.clearTimeout(timer);
  }, [visible, unheard, savedStatus, online, ids]);

  // The one that's open, where that asks nothing of anybody.
  const unread = open?.copied === true && open.results.some((result) => !result.loaded);
  useEffect(() => {
    if (visible && tab === "sent" && unread && open !== null) runner.readCopies(open.id);
  }, [visible, tab, unread, open?.id]);

  const use = (one: Saved): void => {
    setUsed({ ...one });
    composerRef.current?.scrollIntoView({ block: "start", behavior: "smooth" });
  };

  const save = async (terms: Terms, replaces: Saved | null): Promise<string | null> => {
    if (savedStatus === "locked") {
      setTab("saved");
      resultsRef.current?.scrollIntoView({ block: "start", behavior: "smooth" });
      return null;
    }
    return saved.save(terms, replaces);
  };

  const send = (order: Draft, first?: string): void => {
    const { name, language, minutes, account, password, script, wait } = order;
    const targets = order.machines.map((machine) => machine.id);
    if (order.plan !== undefined) {
      const { id, when, catchUp, paused, remove } = order.plan;
      const gone = remove.map((machine) => machine.id);
      const terms = { name, language, minutes, account, script, when, catchUp };
      runner.schedule({ id, paused, ...terms, machines: targets, remove: gone }, machines);
      setTab("schedules");
      setEditing(null);
      setUsed(null);
      setMade((count) => count + 1);
      setDraft(null);
      resultsRef.current?.scrollIntoView({ block: "start", behavior: "smooth" });
      return;
    }
    setTab("sent");
    setOpenId(runner.run({ name, language, minutes, account, password, script, wait, machines: targets, first }, machines));
    setDraft(null);
    // On a phone they're under everything that was just filled in.
    resultsRef.current?.scrollIntoView({ block: "start", behavior: "smooth" });
  };
  // One machine is what was clicked on; more are named first.
  const review = (order: Draft): void =>
    order.machines.length > 1 || (order.plan?.remove.length ?? 0) > 0 ? setDraft(order) : send(order);

  const edit = async ({ id, schedule, machines: planned }: ScheduleGroup): Promise<void> => {
    const has = planned.filter((one) => one.schedule !== null).map(({ machineId }) => machineId);
    const from = has.find((one) => mine.find((machine) => machine.id === one)?.online === true);
    if (from === undefined) return;
    setProblem(null);
    try {
      const { name, language, minutes, account, when, catchUp, paused } = schedule;
      const script = await runner.scriptOf(id, from);
      setEditing({ id, name, language, minutes, account, when, catchUp, paused, script, machines: has });
      setUsed(null);
      setMade((count) => count + 1);
      composerRef.current?.scrollIntoView({ block: "start", behavior: "smooth" });
    } catch (error) {
      setProblem(errorMessage(error));
    }
  };

  // The newest turn: on every machine it has the same id.
  const showRuns = ({ machines: planned }: ScheduleGroup): void => {
    const latest = planned.flatMap((one) => one.schedule?.latest ?? []).sort((a, b) => b.sent - a.sent)[0];
    if (latest === undefined) return;
    setTab("sent");
    setOpenId(latest.id);
    runner.find(latest.id, mine.filter((machine) => planned.some((one) => one.machineId === machine.id)));
  };

  const again = (sent: Sent, results: Result[]): void => {
    if (sent.script === null) return;
    const targets = mine.filter(
      (machine) => results.some((result) => result.machineId === machine.id) && unable(machine, takes, sent) === null,
    );
    if (targets.length > 0) review({ ...sent, script: sent.script, wait: sent.wait || DAY, machines: targets });
  };

  return (
    <div className="scripts">
      <div ref={composerRef} className="scripts-form">
        <Composer
          key={made}
          machines={mine}
          takes={takes}
          editing={editing}
          used={used}
          saved={saved.saved}
          onSave={savedStatus === "ready" || savedStatus === "locked" ? save : null}
          onReview={review}
          onCancel={() => {
            setEditing(null);
            setUsed(null);
            setMade((count) => count + 1);
          }}
        />
      </div>
      <section ref={resultsRef} className="scripts-results" aria-label="Results">
        <div className="block-head">
          <Segmented
            small
            label="What to show"
            options={
              savedStatus === "unsupported"
                ? [["sent", "Sent"], ["schedules", "Schedules"]]
                : [["sent", "Sent"], ["schedules", "Schedules"], ["saved", "Saved"]]
            }
            value={tab}
            onChange={setTab}
          />
          {tab !== "saved" && (
            <button
              type="button"
              className="btn btn-sm"
              disabled={state.looking}
              onClick={() => {
                if (tab === "schedules") return runner.findSchedules(mine);
                runner.lookBack(mine);
                void findWaiting();
                if (savedStatus === "ready") void findCopies();
              }}
            >
              {state.looking ? "Asking the machines…" : tab === "sent" ? "Find earlier ones" : "Find schedules"}
            </button>
          )}
        </div>
        {tab === "saved" && <SavedList scripts={saved} onUse={use} />}
        {tab === "schedules" && (
          <>
            {problem !== null && <Alert>{problem}</Alert>}
            <ScheduleList
              groups={state.schedules}
              asked={state.asked && !state.looking}
              machines={mine}
              runner={runner}
              onEdit={(chosen) => void edit(chosen)}
              onRuns={showRuns}
            />
          </>
        )}
        {tab === "sent" && copiesProblem !== null && <Alert>{copiesProblem}</Alert>}
        {tab === "sent" && waitingProblem !== null && <Alert>{waitingProblem}</Alert>}
        {tab === "sent" && savedStatus === "locked" && (
          <div className="scripts-rest">
            <span>With your password once, this browser can also show results from machines that are off.</span>
            <button type="button" className="btn btn-sm" onClick={() => setTab("saved")}>
              Enter it
            </button>
          </div>
        )}
        {tab === "sent" && state.sent.length > 1 && (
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
        {tab !== "sent" ? null : open === null ? (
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
            onForget={() => scripts.removeCopies(open.id)}
          />
        )}
      </section>
      {draft !== null && <Review draft={draft} onSend={(first) => send(draft, first)} onCancel={() => setDraft(null)} />}
    </div>
  );
}

function toneOf(results: readonly Result[]): Tone {
  const { failed, running, waiting, done } = counts(results);
  if (running > 0) return "accent";
  if (failed > 0) return "err";
  if (waiting > 0) return "warn";
  return done > 0 ? "ok" : "idle";
}

function Composer({
  machines,
  takes,
  editing,
  used,
  saved,
  onSave,
  onReview,
  onCancel,
}: {
  machines: Machine[];
  takes: ReadonlyMap<string, string[]>;
  editing: Editing | null;
  used: Saved | null; // to fill the form in with
  saved: Saved[];
  // Gives back the saved one's id, or null if it couldn't be yet. Null
  // itself if nothing can be saved.
  onSave: ((terms: Terms, replaces: Saved | null) => Promise<string | null>) | null;
  onReview: (draft: Draft) => void;
  onCancel: () => void;
}): JSX.Element {
  const [name, setName] = useState(editing?.name ?? "");
  const [script, setScript] = useState(editing?.script ?? "");
  const [minutes, setMinutes] = useState(editing?.minutes ?? 10);
  const [account, setAccount] = useState<Account>(editing?.account ?? "user");
  // Of the account it was given for, and only until this is sent.
  const [secret, setSecret] = useState<{ account: Account; password: string } | null>(null);
  const password = secret?.account === account ? secret.password : undefined;
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set(editing?.machines));
  const [chosen, setChosen] = useState<string | null>(editing?.language ?? null);
  const [scheduled, setScheduled] = useState(editing !== null);
  const [when, setWhen] = useState<When>(editing?.when ?? EVERY_NIGHT);
  const [catchUp, setCatchUp] = useState(editing?.catchUp ?? true);
  const [wait, setWait] = useState(DAY);
  const [text, setText] = useState("");
  const [tag, setTag] = useState<string | null>(null);
  const [savedId, setSavedId] = useState<string | null>(null); // which saved one this is
  const [before, setBefore] = useState<(Terms & { savedId: string | null }) | null>(null); // what that took the place of
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  // One that's in the form already stays offered: it isn't another kind of
  // script because the machines that run it have gone offline.
  const offered = LANGUAGES.filter(
    ({ id }) =>
      id === chosen || machines.some((machine) => (machine.online ? machine.scripts : takes.get(machine.id))?.includes(id)),
  );
  const kind = offered.find(({ id }) => id === chosen) ?? offered[0] ?? LANGUAGES[0];
  const language = kind?.id ?? "shell";
  const tags = tagCounts(machines);
  const shown = filterMachines(machines, { text, tags: tag === null ? [] : [tag], only: null });
  const why = (machine: Machine): string | null => unable(machine, takes, { language, account, password, scheduled });
  const able = shown.filter((machine) => why(machine) === null);
  // Only what can still be sent to: one may have gone offline since.
  const targets = machines.filter((machine) => picked.has(machine.id) && why(machine) === null);
  const off = targets.filter((machine) => !machine.online);
  // Taken off the schedule that's being changed. One that's offline keeps it
  // as it was, and says so in the list.
  const remove = machines.filter(
    (machine) => machine.online && !picked.has(machine.id) && editing?.machines.includes(machine.id) === true,
  );
  const never = scheduled && when.every === "days" && when.days.length === 0;
  const size = useMemo(() => new TextEncoder().encode(script).length, [script]);
  const terms = (): Terms => ({
    name: name.trim() === "" ? nameOf(script) : name.trim(),
    language,
    minutes,
    account,
    script: script.replace(/\r\n?/g, "\n"),
  });

  const fill = (next: Terms, id: string | null): void => {
    setName(next.name);
    setScript(next.script);
    setMinutes(next.minutes);
    setAccount(next.account);
    setChosen(next.language);
    setSavedId(id);
    setSaving(false);
    setProblem(null);
  };
  useEffect(() => {
    if (used === null) return;
    setBefore(script.trim() === "" || script === used.script ? null : { ...terms(), name, savedId });
    fill(used, used.id);
    // Only when one is chosen.
  }, [used]);

  const source = saved.find(({ id }) => id === savedId) ?? null;
  const save = async (replaces: Saved | null): Promise<void> => {
    if (onSave === null) return;
    setSaving(true);
    setProblem(null);
    try {
      const id = await onSave(terms(), replaces);
      if (id !== null) setSavedId(id);
    } catch (error) {
      setProblem(errorMessage(error));
    } finally {
      setSaving(false);
    }
  };
  const now = terms();
  const unchanged =
    source !== null && (["name", "language", "minutes", "account", "script"] as const).every((key) => source[key] === now[key]);
  const usable = script.trim() !== "" && size <= MAX_SCRIPT_BYTES;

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
      aria-label={editing === null ? "New script" : "Change a schedule"}
      onSubmit={(event) => {
        event.preventDefault();
        const plan = scheduled ? { id: editing?.id, paused: editing?.paused, when, catchUp, remove } : undefined;
        onReview({ ...terms(), password, machines: targets, wait, plan });
      }}
    >
      {editing !== null && (
        <div className="scripts-rest">
          <span>
            Changing the schedule <b>{editing.name}</b>
            {editing.paused && ", which stays paused"}.
          </span>
          <button type="button" className="btn btn-sm" onClick={onCancel}>
            Leave it as it is
          </button>
        </div>
      )}
      {before !== null && (
        <div className="scripts-rest">
          <span>This took the place of what you were writing.</span>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => {
              fill(before, before.savedId);
              setBefore(null);
            }}
          >
            Put it back
          </button>
        </div>
      )}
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
      <div className="field">
        <span className="label">Run it as</span>
        <AccountPicker
          label="Run it as"
          value={account}
          offered={[
            { id: "user", name: null },
            ...accountsIn(machines.flatMap(({ permissions }) => permissions)).map((name) => ({ id: named(name), name })),
            { id: "system", name: `${systemName(language)}, where a machine allows it` },
          ]}
          any={machines.some((machine) => mayAs(machine, "scripts.run", "any"))}
          onSignIn={
            machines.some((machine) => mayWithPassword(machine, "scripts.run"))
              ? async (wanted, given) => {
                  setSecret({ account: wanted, password: given });
                  return wanted;
                }
              : null
          }
          signInAction="Use it"
          onChange={setAccount}
        />
        {password !== undefined && (
          <span className="field-hint">
            Each machine checks the password when the script is sent. It isn't kept, so it's only for machines that are on, and not
            for schedules.
          </span>
        )}
      </div>

      {editing === null && (
        <div className="field">
          <span className="label">When</span>
          <Segmented
            small
            label="When"
            options={[["now", "Now"], ["schedule", "On a schedule"]]}
            value={scheduled ? "schedule" : "now"}
            onChange={(value) => setScheduled(value === "schedule")}
          />
        </div>
      )}
      {scheduled && (
        <>
          <WhenPicker value={when} onChange={setWhen} />
          <label className="check">
            <input type="checkbox" checked={catchUp} onChange={(event) => setCatchUp(event.target.checked)} />
            <span>If a machine is off or asleep then, run it once it's back</span>
          </label>
          <span className="field-hint">By each machine's own clock. The machines keep the schedule and run it without the relay.</span>
        </>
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
            const reason = why(machine);
            return (
              <label key={machine.id} className={reason === null ? "check" : "check off"}>
                <input
                  type="checkbox"
                  disabled={reason !== null}
                  checked={reason === null && picked.has(machine.id)}
                  onChange={(event) => pick([machine.id], event.target.checked)}
                />
                <Dot tone={statusTone(machine)} />
                <span className="truncate">{machine.name}</span>
                {reason !== null ? (
                  <span className="faint">{reason}</span>
                ) : (
                  !machine.online && <span className="faint">off, can wait</span>
                )}
              </label>
            );
          })}
          {shown.length === 0 && <p className="faint">No machine matches.</p>}
        </div>
      </div>
      {off.length > 0 && (
        <label className="field">
          <span className="label">For those that are off, it waits up to</span>
          <select className="select" value={wait} onChange={(event) => setWait(Number(event.target.value))}>
            {WAITS.map(([value, label]) => (
              <option key={value} value={value}>
                {label}
              </option>
            ))}
          </select>
          <span className="field-hint">On your relay, which can't read it. It runs once the machine is back.</span>
        </label>
      )}
      {size > MAX_SCRIPT_BYTES && <Alert>The script is {Math.ceil(size / 1024)} KB, and can be 64 KB at most.</Alert>}
      <button
        type="submit"
        className="btn btn-primary"
        disabled={targets.length === 0 || !usable || never}
      >
        {targets.length === 0
          ? "Choose machines to run it on"
          : never
            ? "Choose days to run it on"
            : `${editing !== null ? "Save on" : scheduled ? "Schedule on" : off.length === targets.length ? "Leave it for" : "Run on"} ${
                targets.length === 1 ? targets[0]?.name : `${targets.length} machines…`
              }`}
      </button>
      {onSave !== null && (
        <div className="scripts-keep">
          <button
            type="button"
            className="btn btn-sm"
            disabled={!usable || saving || unchanged}
            onClick={() => void save(source)}
          >
            {saving ? "Saving…" : unchanged ? "Saved" : source === null ? "Save for later" : "Save the changes"}
          </button>
          {source !== null && !unchanged && (
            <button type="button" className="btn btn-sm" disabled={!usable || saving} onClick={() => void save(null)}>
              Save as a new one
            </button>
          )}
          {source !== null && <span className="faint truncate">{source.name}</span>}
        </div>
      )}
      {problem !== null && <Alert>{problem}</Alert>}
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
  const off = draft.machines.filter((machine) => !machine.online);
  const here = draft.machines.filter((machine) => machine.online);
  const [first, setFirst] = useState(here[0]?.id ?? "");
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
        <h1>
          {draft.plan !== undefined
            ? draft.plan.id === undefined
              ? "Schedule on"
              : "Change it on"
            : here.length === 0
              ? "Leave it for"
              : "Run on"}{" "}
          {plural(draft.machines.length, "machine")}?
        </h1>
        <p className="prose">
          <strong>{draft.name}</strong> will run{asWhom(draft.account, draft.language)} on each of these
          {draft.plan !== undefined && `. ${describeWhen(draft.plan.when)}, by its own clock`}:
        </p>
        <ul>
          {draft.machines.map((machine) => (
            <li key={machine.id}>
              <Dot tone={statusTone(machine)} />
              {machine.name}
              {!machine.owner && <span className="faint truncate">{machine.ownerEmail}</span>}
              {!machine.online && <span className="faint">off</span>}
            </li>
          ))}
        </ul>
        {off.length > 0 && (
          <p className="prose">
            {here.length === 0 ? "They're off" : `${plural(off.length, "of them is", "of them are")} off`}: it waits up to{" "}
            {waitLabel(draft.wait)} for each, and runs once it's back.
          </p>
        )}
        {draft.plan !== undefined && draft.plan.remove.length > 0 && (
          <p className="prose">
            It will be removed from <strong>{draft.plan.remove.map((machine) => machine.name).join(", ")}</strong>.
          </p>
        )}
        {draft.plan !== undefined && (
          <div className="form-row tight">
            <button type="button" className="btn btn-primary" autoFocus onClick={() => onSend()}>
              {draft.plan.id === undefined ? "Schedule it" : "Save it"}
            </button>
            <button type="button" className="btn btn-ghost" onClick={onCancel}>
              Cancel
            </button>
          </div>
        )}
        {draft.plan === undefined && here.length === 0 && (
          <div className="form-row tight">
            <button type="button" className="btn btn-primary" autoFocus onClick={() => onSend()}>
              Leave it for them
            </button>
            <button type="button" className="btn btn-ghost" onClick={onCancel}>
              Cancel
            </button>
          </div>
        )}
        {draft.plan === undefined && here.length > 0 && (
          <>
            <div className="form-row">
              <label className="field">
                <span className="label">Try it on one first</span>
                <select className="select" value={first} onChange={(event) => setFirst(event.target.value)}>
                  {here.map((machine) => (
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
          </>
        )}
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
  onForget,
}: {
  sent: Sent;
  machines: Machine[];
  onStop: () => void;
  onRest: () => void;
  onAgain: (results: Result[]) => void;
  onRead: () => void;
  onForget: () => Promise<void>;
}): JSX.Element {
  const [text, setText] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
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
            {asWhom(sent.account, sent.language)} · {new Date(sent.at).toLocaleString()}
            {!sent.mine && " · sent by someone it's shared with"}
            {sent.schedule !== null && " · on a schedule"}
          </span>
        </div>
        <div className="pane-actions">
          {count.running + count.waiting > 0 && (
            <ConfirmButton
              small
              confirmLabel={`${count.running > 0 ? "Stop on" : "Take it back from"} ${plural(count.running + count.waiting, "machine")}?`}
              onConfirm={onStop}
            >
              {count.running > 0 ? "Stop" : "Take it back"}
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
          {sent.copied && (
            <ConfirmButton
              small
              confirmLabel="Remove the relay's copy?"
              onConfirm={() => void onForget().catch((error: unknown) => setProblem(errorMessage(error)))}
            >
              Remove the copy
            </ConfirmButton>
          )}
        </div>
      </div>
      {problem !== null && <Alert>{problem}</Alert>}

      <div className="scripts-counts" role="status">
        {(["failed", "running", "waiting", "done"] as const).map((bucket) => bucket === "waiting" && count.waiting === 0 ? null : (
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
          <span>Some of the output hasn't been read yet.</span>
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
  const ran = first.phase !== "refused" && first.phase !== "failed" && bucket !== "running" && bucket !== "waiting";
  const silent = first.loaded && ran && lines.length === 0;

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
