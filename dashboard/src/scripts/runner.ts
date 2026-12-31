// Sends a script to several machines and collects what each says, on a
// connection to the relay of its own: a machine keeps one view for each
// connection, and the one in use, or the overview's, mustn't be taken from
// it. The connection is only there while there's something to wait for.
//
// Every machine is asked again after anything drops, for as long as it owes
// an answer. That's safe: a machine runs an id once, however often it's sent.
import type { Account } from "../accounts.js";
import { may, takesPassword } from "../permissions.js";
import type { DashboardCommand, DashboardEvent, Machine } from "../protocol.js";
import type { ChannelMessage } from "../security/e2e.js";
import { SIGNED_IN, SIGN_IN, parseSignedIn, sentence } from "../signIn.js";
import type { Copy, Handed } from "./copies.js";
import type { Left, Waiting } from "./waiting.js";
import { PART_BYTES, type RunRecord, type RunState, SCRIPT_OP, isOver, parseRun } from "./protocol.js";
import { type Planned, type Schedule, type ScheduleGroup, groupSchedules, newScheduleId, parseSchedule } from "./schedules.js";

// "sending": it hasn't said yet that it has it. "refused": it never will.
// "left": it's off, and the script waits for it on the relay. "taken": it has
// had it from there, and hasn't said more.
export type Phase = "sending" | "refused" | "left" | "taken" | RunState;

// How one machine did.
export interface Result {
  machineId: string;
  machine: string;
  hostname: string;
  phase: Phase;
  // Not reachable just now: the script goes on there regardless.
  away: boolean;
  code: number | null;
  message: string | null;
  started: number | null;
  ended: number | null;
  output: string;
  cut: boolean; // the start of its output is gone
  loaded: boolean; // false: there's output that wasn't asked for
  until: number | null; // how long it waits on the relay, in unix seconds
}

export interface Sent {
  id: string;
  name: string;
  language: string;
  minutes: number;
  account: Account;
  at: number; // unix milliseconds
  script: string | null; // null for one that was only found on the machines
  mine: boolean;
  schedule: string | null; // whose turn it was, if nobody sent it just then
  copied: boolean; // the relay has a copy of some of its results
  wait: number; // how many seconds it waits for a machine that's off; 0 for not at all
  results: Result[];
  // Machines it was meant for too, once it's been seen on the first.
  rest: string[];
}

export interface RunnerState {
  sent: Sent[]; // the newest first
  looking: boolean; // asking the machines for earlier ones
  schedules: ScheduleGroup[];
  asked: boolean; // whether the machines were asked for their schedules
}

export const NOTHING_SENT: RunnerState = { sent: [], looking: false, schedules: [], asked: false };

// What it needs of a ViewSession.
export interface ScriptSession {
  readonly join: { statement: string; signature: string };
  isAnsweredBy(statement: string): boolean;
  accept(answer: { statement: string; signature: string; wrappedKey: string }): Promise<void>;
  sealShell(op: number, header: object, data?: Uint8Array): Promise<string> | null;
  openShell(sealed: string): Promise<ChannelMessage | null>;
  abandon(): void;
}

export interface Connection {
  send: (command: DashboardCommand) => boolean;
  close: () => void;
}

export interface RunnerOptions {
  // Opens a connection to the relay; `onClose` once, unless it was closed here.
  connect: (onEvent: (event: DashboardEvent) => void, onClose: () => void) => Connection;
  // Checks the machine's key and starts a session with it, or says why not.
  start: (machine: Machine) => Promise<ScriptSession | { refused: string }>;
  // Asks for a fresh second factor; false if they'd rather not.
  stepUp: () => Promise<boolean>;
  // What a machine is to seal its copy of the results with, for the relay to
  // keep; null for none.
  hand?: (machineId: string) => Promise<Handed | null>;
  // Leaves one on the relay for a machine that's off, and takes it back.
  leave?: (machineId: string, id: string, left: Left, until: number) => Promise<void>;
  takeBack?: (machineId: string, id: string) => Promise<void>;
  onChange: (state: RunnerState) => void;
}

export interface Order {
  name: string;
  language: string;
  minutes: number;
  account?: Account;
  // For the machines that take it. Forgotten once they've all answered.
  password?: string;
  script: string;
  // Machine ids. With `first`, only that one gets it for now.
  machines: string[];
  first?: string;
  // Seconds to wait for those that are off now. Without it, they get it if
  // they're back while this page is open.
  wait?: number;
}

// What's to be a schedule, or to replace one with the same id.
export interface Plan extends Pick<Schedule, "name" | "language" | "minutes" | "account" | "when" | "catchUp"> {
  id?: string;
  paused?: boolean;
  script: string;
  machines: string[];
  // Those that have it and shouldn't any more.
  remove?: string[];
}

// Something asked about schedules, until the machine answers. Each can be
// asked twice and comes to the same.
interface Task {
  machineId: string;
  id: string; // the schedule's, or LIST
  say: (link: Link) => void;
  done: (error: string | null) => void;
  text?: Uint8Array[]; // of its script, as it comes
}

interface Job {
  id: string;
  machineId: string;
  result: Result;
  known: boolean; // the machine said it has it
  wanted: boolean; // there's more to hear
  stopping: boolean;
  received: number;
  decoder: TextDecoder;
  copy: Copy | null;
  onlyCopy: boolean; // the machine hasn't said anything of it
  reading: boolean; // the copy
  quiet: boolean; // not worth asking for a code
  listed: boolean; // the relay still says it came to nothing
}

interface Link {
  machineId: string;
  session: ScriptSession | null;
  handed: Handed | null;
  accepted: boolean;
  elevated: boolean;
  asked: boolean; // for a fresh factor, for this link
  ready: boolean;
  listing: boolean; // part of its schedules came, and there are more
  // The accounts signed in to with a password, by what they're to be called.
  signedIn: Map<Account, Account>;
  sending: Promise<void>;
  receiving: Promise<void>;
}

// Kept of a machine's output here, as there.
const KEEP_CHARS = 256 * 1024;
const RETRY_BASE_MS = 1000;
const RETRY_MAX_MS = 30_000;
const IDLE_MS = 5000;
const STEP_UP_MS = 60_000;
const LIST = "schedules"; // too short for a schedule's own id
// Under what the relay takes from one connection, over which it drops.
const BYTES_PER_SECOND = 512 * 1024;

// Why a machine didn't take one that was left for it.
const PROBLEMS: Record<string, string> = {
  expired: "It wasn't back in time.",
  refused: "The machine refused it: your access may have changed since.",
  unreadable: "The machine couldn't open it: it has a new key. Send it again.",
};

const messageOf = (error: unknown): string => (error instanceof Error ? error.message : String(error));

export class ScriptRunner {
  private jobs: Job[] = [];
  private readonly sent = new Map<string, Omit<Sent, "results" | "copied">>();
  private readonly passwords = new Map<string, string>(); // by the script's id
  private readonly links = new Map<string, Link>();
  private readonly looking = new Set<string>();
  private readonly finding = new Set<string>(); // runs to read as soon as they're listed
  private tasks: Task[] = [];
  private readonly planned = new Map<string, Planned[]>(); // by the schedule's id
  private readonly plans = new Map<string, Schedule>(); // as they were sent from here
  private asked = false;
  private machines = new Map<string, Machine>();
  private connection: Connection | null = null;
  private able = false; // connected, and it has said which machines there are
  private attempt = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private steppingUp: Promise<boolean> | null = null;
  private freeAt = 0; // when the next bytes may go

  constructor(private readonly options: RunnerOptions) {}

  // Returns its id.
  run(order: Order, machines: readonly Machine[]): string {
    const id = crypto.randomUUID();
    const now = order.first === undefined ? order.machines : [order.first];
    this.sent.set(id, {
      id,
      name: order.name,
      language: order.language,
      minutes: order.minutes,
      account: order.account ?? "user",
      at: Date.now(),
      script: order.script,
      mine: true,
      schedule: null,
      wait: order.wait ?? 0,
      rest: order.machines.filter((machine) => !now.includes(machine)),
    });
    if (order.password !== undefined) this.passwords.set(id, order.password);
    this.add(id, now, machines);
    return id;
  }

  // The machines it was held back from, now that the first has shown it.
  runRest(id: string, machines: readonly Machine[]): void {
    const sent = this.sent.get(id);
    if (sent === undefined) return;
    const { rest } = sent;
    sent.rest = [];
    this.add(id, rest, machines);
  }

  stop(id: string): void {
    const sent = this.sent.get(id);
    if (sent !== undefined) sent.rest = [];
    for (const job of this.jobs) {
      if (job.id === id && job.result.phase === "left") void this.takeBack(job);
      if (job.id !== id || !this.isGoing(job)) continue;
      job.quiet = false;
      job.stopping = true;
      job.wanted = true;
      const link = this.links.get(job.machineId);
      if (link?.ready === true) this.say(link, SCRIPT_OP.stop, { id });
    }
    this.publish();
    this.settle();
  }

  // Has every machine that's there say what it ran before.
  lookBack(machines: readonly Machine[]): void {
    for (const machine of machines) {
      if (!machine.online || (machine.scripts ?? []).length === 0 || machine.singleView) continue;
      this.looking.add(machine.id);
      const link = this.links.get(machine.id);
      if (link?.ready === true) this.say(link, SCRIPT_OP.runs, { id: "runs" });
    }
    this.publish();
    this.settle();
  }

  // Fetches the output of an earlier one: the relay's copy of it if there is
  // one, or else what the machines still have.
  read(id: string): void {
    for (const job of this.jobs) {
      if (job.id !== id || job.result.loaded || job.wanted) continue;
      if (job.copy !== null) {
        void this.readCopy(job, job.copy, true);
        continue;
      }
      job.wanted = true;
      job.quiet = false;
      const link = this.links.get(job.machineId);
      if (link?.ready === true) this.ask(link, job);
    }
    this.settle();
  }

  // What's left from here, to be passed on to showWaiting: take it before the
  // relay is asked, or one that's left meanwhile seems to be gone from it.
  left(): ReadonlySet<Result> {
    return new Set(this.jobs.map(({ result }) => result).filter(({ phase }) => phase === "left"));
  }

  // What waits on the relay for machines that are off, all of it. What was
  // left from here and isn't there any more, its machine has.
  showWaiting(waiting: readonly Waiting[], machines: readonly Machine[], left = this.left()): void {
    const listed = new Map(waiting.map((one) => [`${one.machineId} ${one.id}`, one]));
    const name = (): void => {
      for (const { id, run } of waiting) {
        const sent = this.sent.get(id);
        if (run === null || sent === undefined || sent.script !== null) continue;
        const { name, language, minutes, account, sent: at } = run;
        Object.assign(sent, { name, language, minutes, account, at });
      }
    };
    for (const job of this.jobs) {
      const one = listed.get(`${job.machineId} ${job.id}`);
      listed.delete(`${job.machineId} ${job.id}`);
      if (one !== undefined) this.settleLeft(job, one);
      else if (job.result.phase === "left" && left.has(job.result)) {
        job.known = true;
        job.result.phase = "taken";
        job.result.loaded = false;
        // It may tell more, if that takes no code.
        job.quiet = job.wanted = machines.find(({ id }) => id === job.machineId)?.online === true;
        const link = this.links.get(job.machineId);
        if (job.wanted && link?.ready === true) this.ask(link, job);
      }
    }
    for (const one of listed.values()) {
      const machine = machines.find(({ id }) => id === one.machineId);
      if (machine === undefined) continue;
      if (!this.sent.has(one.id)) {
        const nameless = { name: "Script", language: "", minutes: 0, account: "user" as const, at: 0 };
        this.sent.set(one.id, { id: one.id, ...nameless, mine: true, schedule: null, script: null, wait: 0, rest: [] });
      }
      const job = this.job(one.id, machine);
      job.wanted = false;
      job.result.phase = "left";
      this.settleLeft(job, one);
    }
    name(); // which a browser may only learn once it's unlocked
    this.publish();
    this.settle();
  }

  private settleLeft(job: Job, { until, problem }: Waiting): void {
    if (job.result.phase !== "left") return;
    job.result.until = until;
    if (problem === null) return;
    job.listed = true;
    job.result.phase = "refused";
    job.result.message = PROBLEMS[problem] ?? "The machine refused it.";
  }

  private async leave(job: Job, sent: Omit<Sent, "results" | "copied">): Promise<void> {
    const { name, language, minutes, account, script } = sent;
    const until = Math.floor(Date.now() / 1000) + sent.wait;
    job.wanted = false;
    try {
      await this.options.leave?.(job.machineId, job.id, { name, language, minutes, account, script: script ?? "" }, until);
      if (job.result.phase !== "sending") return;
      job.result.phase = "left";
      job.result.until = until;
      if (job.stopping) await this.takeBack(job);
    } catch (error) {
      job.result.phase = "refused";
      job.result.message = messageOf(error);
    }
    job.stopping = false;
    this.publish();
  }

  private async takeBack(job: Job): Promise<void> {
    try {
      await this.options.takeBack?.(job.machineId, job.id);
      if (job.result.phase !== "left") return;
      job.result.phase = "stopped";
      job.result.message = "It was taken back before the machine had it.";
    } catch (error) {
      job.result.message = `It couldn't be taken back: ${messageOf(error)}`;
    }
    this.publish();
  }

  // As much of that as takes no machine, and so no code either.
  readCopies(id: string): void {
    for (const job of this.jobs) {
      if (job.id === id && job.copy !== null && !job.result.loaded && !job.wanted) void this.readCopy(job, job.copy);
    }
  }

  // What the relay has copies of. They're only read when they're asked for,
  // or when the machine can't say the rest itself.
  showCopies(copies: readonly Copy[], machines: readonly Machine[]): void {
    const known = new Map(this.jobs.map((job) => [`${job.machineId} ${job.id}`, job]));
    for (const copy of copies) {
      const machine = machines.find(({ id }) => id === copy.machineId);
      if (machine === undefined) continue;
      const { run } = copy;
      const before = known.get(`${machine.id} ${run.id}`);
      if (before !== undefined) {
        before.copy = copy;
        const { phase } = before.result;
        const unheard = phase === "left" || (phase === "taken" && (!before.wanted || before.quiet));
        if (unheard || (before.wanted && before.result.away) || (this.isGoing(before) && !machine.online)) {
          this.take(before, run);
          void this.readCopy(before, copy);
        }
        continue;
      }
      const job = this.found(run, machine);
      job.copy = copy;
      job.onlyCopy = true;
      if (!job.result.loaded && this.finding.has(run.id)) void this.readCopy(job, copy);
    }
    this.publish();
    this.settle();
  }

  // The relay has none of it any more. What was only known from there goes.
  forgetCopies(id: string): void {
    const gone = this.jobs.filter((job) => job.id === id && (job.onlyCopy || job.listed));
    this.jobs = this.jobs.filter((job) => !gone.includes(job));
    for (const job of this.jobs) if (job.id === id) job.copy = null;
    // What the relay only listed as having come to nothing.
    for (const job of gone) if (job.listed) this.options.takeBack?.(job.machineId, id).catch(() => {});
    if (this.sent.get(id)?.script === null && !this.jobs.some((job) => job.id === id)) this.sent.delete(id);
    this.publish();
  }

  // With `otherwise`, the machine is asked if it can't be.
  private async readCopy(job: Job, copy: Copy, otherwise = false): Promise<void> {
    if (job.reading) return;
    job.reading = true;
    job.wanted = false;
    try {
      const output = await copy.read();
      if (job.wanted || job.copy !== copy) return; // asked of the machine meanwhile
      job.received = copy.run.length;
      job.result.output = new TextDecoder().decode(output);
      job.result.cut = copy.run.from > 0;
      job.result.loaded = true;
      job.result.away = false;
      job.stopping = false;
    } catch (error) {
      if (job.copy !== copy) return;
      job.copy = null;
      job.result.loaded = false;
      if (this.machines.get(job.machineId)?.online === false) {
        job.result.message = `The relay's copy couldn't be read: ${messageOf(error)}`;
      } else if (otherwise) {
        this.read(job.id); // the machine may have it still
      }
    } finally {
      job.reading = false;
    }
    this.publish();
    this.settle();
  }

  // One that the machines ran by themselves, with its output.
  find(id: string, machines: readonly Machine[]): void {
    this.finding.add(id);
    this.read(id);
    this.lookBack(machines);
  }

  // Has the machines this account may schedule on say what runs by itself.
  findSchedules(machines: readonly Machine[]): void {
    this.asked = true;
    for (const machine of machines) {
      if (!machine.online || (machine.scripts ?? []).length === 0 || !may(machine, "scripts.schedule")) continue;
      this.do({
        machineId: machine.id,
        id: LIST,
        say: (link) => this.say(link, SCRIPT_OP.schedules, { id: LIST }),
        done: () => {},
      });
    }
    this.publish();
    this.settle();
  }

  // Returns its id.
  schedule(plan: Plan, machines: readonly Machine[]): string {
    const id = plan.id ?? newScheduleId();
    const script = new TextEncoder().encode(plan.script);
    const { name, language, minutes, account, when, catchUp, paused = false } = plan;
    const header = {
      id,
      name,
      language,
      minutes,
      length: script.length,
      when,
      catch_up: catchUp,
      paused,
      account,
    };
    this.asked = true;
    this.plans.set(id, { id, name, language, minutes, account, when, catchUp, paused, next: null, latest: null });
    this.change(id, plan.machines, machines, (link) => {
      this.say(link, SCRIPT_OP.schedule, { ...header, ...copied(link) }, script.subarray(0, PART_BYTES));
      this.sayRest(link, id, script);
    });
    this.remove(id, plan.remove ?? [], machines);
    this.settle();
    return id;
  }

  unschedule(id: string, targets: readonly string[], machines: readonly Machine[]): void {
    this.remove(id, targets, machines);
    this.settle();
  }

  pause(id: string, paused: boolean, targets: readonly string[], machines: readonly Machine[]): void {
    this.change(id, targets, machines, (link) => this.say(link, SCRIPT_OP.pause, { id, paused }));
    this.settle();
  }

  // A schedule's script, from a machine that has it.
  scriptOf(id: string, machineId: string): Promise<string> {
    return new Promise((resolve, reject) => {
      const text: Uint8Array[] = [];
      this.do({
        machineId,
        id,
        text,
        say: (link) => {
          text.length = 0;
          this.say(link, SCRIPT_OP.script, { id });
        },
        done: (error) => (error === null ? resolve(new TextDecoder().decode(join(text))) : reject(new Error(error))),
      });
      this.settle();
    });
  }

  private remove(id: string, targets: readonly string[], machines: readonly Machine[]): void {
    this.change(id, targets, machines, (link) => this.say(link, SCRIPT_OP.unschedule, { id }));
  }

  private change(id: string, targets: readonly string[], machines: readonly Machine[], say: (link: Link) => void): void {
    for (const machineId of targets) {
      const machine = machines.find((candidate) => candidate.id === machineId);
      if (machine === undefined) continue;
      const planned = this.plannedOn(id, machine);
      planned.busy = true;
      planned.message = null;
      this.do({
        machineId,
        id,
        say,
        done: (error) => {
          planned.busy = false;
          planned.message = error;
        },
      });
    }
    this.publish();
  }

  private plannedOn(id: string, machine: Machine): Planned {
    const all = this.planned.get(id) ?? [];
    this.planned.set(id, all);
    let planned = all.find((one) => one.machineId === machine.id);
    if (planned === undefined) {
      planned = { machineId: machine.id, machine: machine.name, schedule: null, busy: false, message: null };
      all.push(planned);
    }
    return planned;
  }

  // The last thing asked of a schedule is what counts.
  private do(task: Task): void {
    const same = (other: Task): boolean => other.machineId === task.machineId && other.id === task.id;
    for (const other of this.tasks.filter(same)) if (other.text !== undefined) other.done("It was changed meanwhile.");
    this.tasks = [...this.tasks.filter((other) => !same(other)), task];
    const link = this.links.get(task.machineId);
    if (link?.ready === true) task.say(link);
  }

  private finish(machineId: string, id: string | null, error: string | null): void {
    const over = this.tasks.filter((task) => task.machineId === machineId && (id === null || task.id === id));
    this.tasks = this.tasks.filter((task) => !over.includes(task));
    for (const task of over) task.done(error);
  }

  // Lets go of everything. Machines go on with what they have.
  close(): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
    this.hangUp();
  }

  private isGoing(job: Job): boolean {
    const { phase } = job.result;
    return phase === "sending" || phase === "taken" || phase === "waiting" || phase === "running";
  }

  private add(id: string, targets: readonly string[], machines: readonly Machine[]): void {
    const leaving: [Job, Omit<Sent, "results" | "copied">][] = [];
    for (const machineId of targets) {
      const machine = machines.find((candidate) => candidate.id === machineId);
      if (machine === undefined) continue;
      const job = this.job(id, machine);
      const sent = this.sent.get(id);
      if (!machine.online && sent !== undefined && takesPassword(machine, "scripts.run", sent.account)) {
        job.wanted = false;
        job.result.phase = "refused";
        job.result.message = "It's off, and the password isn't kept until it's back.";
        continue;
      }
      if (!machine.online && sent !== undefined && sent.wait > 0) {
        job.wanted = false;
        leaving.push([job, sent]);
        continue;
      }
      const link = this.links.get(machineId);
      if (link?.ready === true) this.ask(link, job);
    }
    this.publish();
    this.settle();
    // One after the other: the first may ask for a code.
    void leaving.reduce((before, [job, sent]) => before.then(() => this.leave(job, sent)), Promise.resolve());
  }

  private job(id: string, machine: Machine): Job {
    const job: Job = {
      id,
      machineId: machine.id,
      result: {
        machineId: machine.id,
        machine: machine.name,
        hostname: machine.hostname,
        phase: "sending",
        away: false,
        code: null,
        message: null,
        started: null,
        ended: null,
        output: "",
        cut: false,
        loaded: true,
        until: null,
      },
      known: false,
      wanted: true,
      stopping: false,
      received: 0,
      decoder: new TextDecoder(),
      copy: null,
      onlyCopy: false,
      reading: false,
      quiet: false,
      listed: false,
    };
    this.jobs.push(job);
    return job;
  }

  // Has a connection, and a view of every machine that owes something, and
  // lets go of the others.
  private settle(): void {
    for (const id of this.passwords.keys()) {
      const waiting = this.jobs.some((job) => job.id === id && job.wanted && !job.known);
      if (!waiting && (this.sent.get(id)?.rest.length ?? 0) === 0) this.passwords.delete(id);
    }
    const wanted = this.owing();
    if (wanted.size === 0) {
      if (this.connection !== null && this.timer === null) this.later(IDLE_MS, () => this.hangUp());
      return;
    }
    if (this.connection === null) {
      if (this.timer === null) this.connect();
      return;
    }
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
    if (!this.able) return;
    for (const id of wanted) {
      const machine = this.machines.get(id);
      if (machine?.online === true) {
        if (!this.links.has(id)) this.open(machine);
        continue;
      }
      if (this.looking.delete(id)) this.publish();
      if (this.tasks.some((task) => task.machineId === id)) {
        this.finish(id, null, "It went offline before it answered.");
        this.publish();
      }
      if (machine === undefined) this.refuse(id, "You no longer have access to this machine.");
      else this.setAway(id, true);
    }
    for (const id of [...this.links.keys()]) if (!wanted.has(id)) this.drop(id, true);
  }

  private owing(): Set<string> {
    const jobs = this.jobs.filter((job) => job.wanted);
    return new Set([...this.looking, ...[...jobs, ...this.tasks].map(({ machineId }) => machineId)]);
  }

  private later(delay: number, act: () => void): void {
    this.timer = setTimeout(() => {
      this.timer = null;
      act();
    }, delay);
  }

  private connect(): void {
    let mine: Connection | null = null;
    mine = this.connection = this.options.connect(
      (event) => {
        if (this.connection === mine) this.handle(event);
      },
      () => {
        if (this.connection !== mine) return;
        this.connection = null;
        this.able = false;
        for (const id of [...this.links.keys()]) this.drop(id, false);
        for (const job of this.jobs) if (job.wanted) job.result.away = true;
        this.publish();
        const delay = Math.min(RETRY_MAX_MS, RETRY_BASE_MS * 2 ** this.attempt);
        this.attempt += 1;
        this.later(delay, () => this.settle());
      },
    );
  }

  private hangUp(): void {
    for (const id of [...this.links.keys()]) this.drop(id, false);
    const { connection } = this;
    this.connection = null;
    this.able = false;
    connection?.close();
  }

  private handle(event: DashboardEvent): void {
    switch (event.type) {
      case "snapshot":
        this.attempt = 0;
        this.machines = new Map(event.machines.map((machine) => [machine.id, machine]));
        // One that doesn't know such views would capture every screen.
        this.able = event.numbers === true;
        if (!this.able) {
          for (const id of this.owing()) this.refuse(id, "This relay is too old for scripts: update it.");
          return;
        }
        this.settle();
        return;
      case "machine_updated":
        this.machines.set(event.machine.id, event.machine);
        this.settle();
        return;
      case "machine_removed":
        this.machines.delete(event.id);
        this.drop(event.id, false);
        this.settle();
        return;
      default:
    }
    if (!("deviceId" in event)) return;
    const link = this.links.get(event.deviceId);
    if (link === undefined) return;
    const { session } = link;
    const stillHere = (): boolean => this.links.get(link.machineId) === link;
    switch (event.type) {
      case "view_accepted":
        if (session?.isAnsweredBy(event.statement) !== true) return;
        session.accept(event).then(
          () => {
            link.accepted = true;
            if (stillHere()) this.checkReady(link);
          },
          (error: unknown) => {
            if (stillHere()) this.refuse(link.machineId, messageOf(error));
          },
        );
        return;
      case "elevation":
        link.elevated = event.elevated;
        if (event.elevated) this.checkReady(link);
        else if (this.onlyQuiet(link.machineId)) this.letBe(link.machineId);
        else if (link.asked) this.refuse(link.machineId, "It needs a fresh code.");
        else void this.elevate(link);
        return;
      case "shell":
        if (session === null) return;
        link.receiving = link.receiving
          .then(() => session.openShell(event.sealed))
          .then((opened) => {
            if (opened !== null && stillHere()) this.hear(link, opened);
          })
          .catch((error: unknown) => console.error("script message:", error));
        return;
      case "view_rejected":
        this.refuse(link.machineId, event.reason);
        return;
      case "capture_ended": {
        // It went away; its machine_updated says when it's back.
        this.drop(link.machineId, false);
        const machine = this.machines.get(link.machineId);
        if (machine !== undefined) this.machines.set(machine.id, { ...machine, online: false });
        this.settle();
        return;
      }
      default:
    }
  }

  // Whether nobody asked for anything of this machine just now.
  private onlyQuiet(machineId: string): boolean {
    const asked = this.looking.has(machineId) || this.tasks.some((task) => task.machineId === machineId);
    return !asked && this.jobs.every((job) => job.machineId !== machineId || !job.wanted || job.quiet);
  }

  private letBe(machineId: string): void {
    for (const job of this.jobs) if (job.machineId === machineId) job.wanted = false;
    this.drop(machineId, true); // asked again, it says again whether it needs one
    this.settle();
  }

  // Once for all of them: each machine's view says it separately.
  private async elevate(link: Link): Promise<void> {
    link.asked = true;
    // One that says so a moment later isn't worth another code.
    this.steppingUp ??= this.options.stepUp().then((given) => {
      setTimeout(() => (this.steppingUp = null), given ? STEP_UP_MS : 0);
      return given;
    });
    const confirmed = await this.steppingUp;
    if (this.links.get(link.machineId) !== link) return;
    if (confirmed) this.connection?.send({ type: "elevate", deviceId: link.machineId });
    else this.refuse(link.machineId, "It wasn't confirmed with a code.");
  }

  private open(machine: Machine): void {
    const link: Link = {
      machineId: machine.id,
      session: null,
      handed: null,
      accepted: false,
      elevated: false,
      asked: false,
      ready: false,
      listing: false,
      signedIn: new Map(),
      sending: Promise.resolve(),
      receiving: Promise.resolve(),
    };
    this.links.set(machine.id, link);
    const stillHere = (): boolean => this.links.get(machine.id) === link;
    // Without a copy, rather than not at all.
    const hand = Promise.resolve(this.options.hand?.(machine.id) ?? null).catch(() => null);
    Promise.all([this.options.start(machine), hand]).then(
      ([session, handed]) => {
        if (!stillHere()) return;
        link.handed = handed;
        if ("refused" in session) {
          this.refuse(machine.id, session.refused);
          return;
        }
        link.session = session;
        this.connection?.send({ type: "start_view", deviceId: machine.id, join: session.join, numbers: true });
      },
      (error: unknown) => {
        if (stillHere()) this.refuse(machine.id, messageOf(error));
      },
    );
  }

  private checkReady(link: Link): void {
    if (link.ready || !link.accepted || !link.elevated) return;
    link.ready = true;
    this.setAway(link.machineId, false);
    for (const job of this.jobs) if (job.wanted && job.machineId === link.machineId) this.ask(link, job);
    if (this.looking.has(link.machineId)) this.say(link, SCRIPT_OP.runs, { id: "runs" });
    for (const task of this.tasks) if (task.machineId === link.machineId) task.say(link);
  }

  // For the rest of its output, or first to run it at all.
  private ask(link: Link, job: Job): void {
    const { id } = job;
    const sent = this.sent.get(id);
    if (sent === undefined) return;
    if (job.known || sent.script === null) {
      this.say(link, SCRIPT_OP.watch, { id, offset: job.received });
    } else {
      const script = new TextEncoder().encode(sent.script);
      const { name, language, minutes } = sent;
      const machine = this.machines.get(link.machineId);
      const password = this.passwords.get(id);
      const account = link.signedIn.get(sent.account);
      const takes = machine !== undefined && takesPassword(machine, "scripts.run", sent.account);
      if (password !== undefined && takes && account === undefined) {
        this.say(link, SIGN_IN, { id, account: sent.account }, new TextEncoder().encode(password));
        return; // it's sent once that's answered
      }
      const header = { id, name, language, minutes, length: script.length, account: account ?? sent.account };
      this.say(link, SCRIPT_OP.run, { ...header, ...copied(link) }, script.subarray(0, PART_BYTES));
      this.sayRest(link, id, script);
    }
    if (job.stopping) this.say(link, SCRIPT_OP.stop, { id });
  }

  private sayRest(link: Link, id: string, script: Uint8Array): void {
    for (let offset = PART_BYTES; offset < script.length; offset += PART_BYTES) {
      this.say(link, SCRIPT_OP.part, { id, offset }, script.subarray(offset, offset + PART_BYTES));
    }
  }

  private say(link: Link, op: number, header: object, data?: Uint8Array): void {
    const sealed = link.session?.sealShell(op, header, data) ?? null;
    if (sealed === null) return;
    link.sending = link.sending
      .then(() => sealed)
      .then(async (payload) => {
        await this.pace(payload.length);
        if (this.links.get(link.machineId) === link) {
          this.connection?.send({ type: "shell", deviceId: link.machineId, sealed: payload });
        }
      })
      .catch((error: unknown) => console.error("sending to a machine:", error));
  }

  private async pace(bytes: number): Promise<void> {
    const now = Date.now();
    const wait = this.freeAt - now;
    this.freeAt = Math.max(this.freeAt, now) + (bytes / BYTES_PER_SECOND) * 1000;
    if (wait > 0) await new Promise((resolve) => setTimeout(resolve, wait));
  }

  private hear(link: Link, { op, header: raw, data }: ChannelMessage): void {
    const header = (typeof raw === "object" && raw !== null ? raw : {}) as Record<string, unknown>;
    if (op === SCRIPT_OP.listed) {
      this.hearList(link, data);
      if (header.last === true) this.looking.delete(link.machineId);
      this.publish();
      this.settle();
      return;
    }
    const { machineId } = link;
    const task = this.tasks.find((candidate) => candidate.id === header.id && candidate.machineId === machineId);
    if (op === SCRIPT_OP.scheduled || (task !== undefined && (op === SCRIPT_OP.text || op === SCRIPT_OP.error))) {
      if (op === SCRIPT_OP.scheduled) this.hearSchedules(link, header, data);
      if (op === SCRIPT_OP.text && task !== undefined) {
        if (task.text === undefined) return;
        task.text.push(data);
        const length = task.text.reduce((sum, part) => sum + part.length, 0);
        if (typeof header.length === "number" && length < header.length) return;
        this.finish(machineId, task.id, null);
      }
      if (op === SCRIPT_OP.error) {
        this.finish(machineId, String(header.id), typeof header.message === "string" ? header.message : "The machine refused.");
      }
      this.publish();
      this.settle();
      return;
    }
    const job = this.jobs.find((candidate) => candidate.id === header.id && candidate.machineId === link.machineId);
    if (job === undefined) return;
    if (op === SIGNED_IN) {
      const answer = parseSignedIn(raw);
      const wanted = this.sent.get(job.id)?.account;
      if (answer === null || wanted === undefined || !job.wanted || job.known) return;
      if (answer.problem === null) {
        link.signedIn.set(wanted, answer.account);
        this.ask(link, job);
        return;
      }
      job.result.phase = "refused";
      job.result.message = sentence(answer.problem);
      job.wanted = false;
    } else if (op === SCRIPT_OP.state) {
      const run = parseRun(header);
      if (run === null) return;
      this.take(job, run);
      if (run.from > job.received) {
        job.received = run.from;
        this.cut(job);
      }
      this.checkComplete(job, run.length);
    } else if (op === SCRIPT_OP.output) {
      const offset = typeof header.offset === "number" ? header.offset : 0;
      if (offset < job.received) return; // seen already
      if (offset > job.received) this.cut(job);
      job.received = offset + data.length;
      this.append(job, job.decoder.decode(data, { stream: true }));
      this.say(link, SCRIPT_OP.ack, { id: job.id, received: job.received });
      this.checkComplete(job, this.lengths.get(job) ?? Infinity);
    } else if (op === SCRIPT_OP.error) {
      if (!job.known || job.result.phase === "taken") job.result.phase = "refused";
      job.result.message = typeof header.message === "string" ? header.message : "The machine refused.";
      job.wanted = false;
    } else {
      return;
    }
    this.publish();
    this.settle();
  }

  // How much a script that's over printed in all.
  private readonly lengths = new WeakMap<Job, number>();

  private take(job: Job, run: RunRecord): void {
    const { result } = job;
    job.known = true;
    result.phase = run.state;
    result.away = false;
    result.code = run.code;
    result.message = run.message;
    result.started = run.started;
    result.ended = run.ended;
    if (isOver(run.state)) this.lengths.set(job, run.length);
  }

  private checkComplete(job: Job, length: number): void {
    const { phase } = job.result;
    if (phase === "sending" || phase === "refused" || phase === "left" || phase === "taken") return;
    if (!isOver(phase) || job.received < length) return;
    job.wanted = false;
    job.stopping = false;
    job.result.loaded = true;
  }

  private cut(job: Job): void {
    job.result.cut = true;
    job.result.output = "";
    job.decoder = new TextDecoder();
  }

  private append(job: Job, text: string): void {
    const output = job.result.output + text;
    // Now and then rather than every time.
    if (output.length <= KEEP_CHARS * 1.25) {
      job.result.output = output;
      return;
    }
    const start = output.length - KEEP_CHARS;
    const line = output.indexOf("\n", start);
    job.result.output = output.slice(line === -1 ? start : line + 1);
    job.result.cut = true;
  }

  private hearList(link: Link, data: Uint8Array): void {
    const machine = this.machines.get(link.machineId);
    let runs: unknown;
    try {
      runs = JSON.parse(new TextDecoder().decode(data));
    } catch {
      return;
    }
    if (!Array.isArray(runs) || machine === undefined) return;
    for (const run of runs.map(parseRun)) {
      if (run === null) continue;
      const known = this.jobs.find((job) => job.id === run.id && job.machineId === link.machineId);
      if (known !== undefined) {
        known.onlyCopy = false;
        continue;
      }
      const job = this.found(run, machine);
      if (!job.result.loaded && this.finding.has(run.id)) {
        job.wanted = true;
        this.ask(link, job);
      }
    }
  }

  // One that wasn't sent from here, or not since this page was opened.
  private found(run: RunRecord, machine: Machine): Job {
    if (!this.sent.has(run.id)) {
      const { id, name, language, minutes, account, sent: at, mine, schedule } = run;
      this.sent.set(id, { id, name, language, minutes, account, at, mine, schedule, script: null, wait: 0, rest: [] });
    }
    const job = this.job(run.id, machine);
    this.take(job, run);
    job.wanted = false;
    job.result.loaded = isOver(run.state) && run.length === 0;
    return job;
  }

  // All a machine has, or how one of them is now that it was changed.
  private hearSchedules(link: Link, { id, last }: Record<string, unknown>, data: Uint8Array): void {
    const machine = this.machines.get(link.machineId);
    let parsed: unknown;
    try {
      parsed = JSON.parse(new TextDecoder().decode(data));
    } catch {
      return;
    }
    if (!Array.isArray(parsed) || machine === undefined || typeof id !== "string") return;
    const schedules = parsed.map(parseSchedule).filter((schedule) => schedule !== null);
    // Said of those it has after this, unless one is on its way.
    if (id === LIST && !link.listing) this.forget(machine.id, (one) => !one.busy);
    link.listing = id === LIST && last !== true;
    if (id !== LIST && schedules.length === 0) this.forget(machine.id, () => true, id);
    for (const schedule of schedules) {
      const planned = this.plannedOn(schedule.id, machine);
      planned.schedule = schedule;
      planned.machine = machine.name;
    }
    if (last === true) this.finish(machine.id, id, null);
  }

  private forget(machineId: string, which: (planned: Planned) => boolean, only?: string): void {
    for (const [id, all] of [...this.planned]) {
      if (only !== undefined && only !== id) continue;
      const left = all.filter((one) => one.machineId !== machineId || !which(one));
      if (left.length > 0) this.planned.set(id, left);
      else this.planned.delete(id);
    }
  }

  private refuse(machineId: string, reason: string): void {
    this.looking.delete(machineId);
    this.finish(machineId, null, reason);
    for (const job of this.jobs) {
      if (job.machineId !== machineId || !job.wanted) continue;
      job.wanted = false;
      job.stopping = false;
      if (!job.known) job.result.phase = "refused";
      job.result.message = reason;
    }
    this.drop(machineId, true);
    this.publish();
    this.settle();
  }

  private setAway(machineId: string, away: boolean): void {
    for (const job of this.jobs) {
      if (job.machineId !== machineId || !job.wanted || job.result.away === away) continue;
      job.result.away = away;
      this.publish();
    }
  }

  private drop(machineId: string, tell: boolean): void {
    const link = this.links.get(machineId);
    if (link === undefined) return;
    this.links.delete(machineId);
    link.session?.abandon();
    if (tell && link.session !== null) this.connection?.send({ type: "stop_view", deviceId: machineId });
  }

  private publish(): void {
    const jobs = new Map<string, Job[]>();
    for (const job of this.jobs) {
      const these = jobs.get(job.id);
      if (these === undefined) jobs.set(job.id, [job]);
      else these.push(job);
    }
    const sent = [...this.sent.values()].map((one) => {
      const these = jobs.get(one.id) ?? [];
      return { ...one, copied: these.some((job) => job.copy !== null || job.listed), results: these.map((job) => ({ ...job.result })) };
    });
    sent.sort((a, b) => b.at - a.at);
    this.options.onChange({
      sent,
      looking: this.looking.size > 0 || this.tasks.some((task) => task.id === LIST),
      schedules: groupSchedules(new Map([...this.planned].map(([id, all]) => [id, all.map((one) => ({ ...one }))])), this.plans),
      asked: this.asked,
    });
  }
}

const copied = (link: Link): { copy?: Handed } => (link.handed === null ? {} : { copy: link.handed });

function join(parts: readonly Uint8Array[]): Uint8Array {
  const whole = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let offset = 0;
  for (const part of parts) {
    whole.set(part, offset);
    offset += part.length;
  }
  return whole;
}
