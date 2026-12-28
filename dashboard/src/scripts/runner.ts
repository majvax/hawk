// Sends a script to several machines and collects what each says, on a
// connection to the relay of its own: a machine keeps one view for each
// connection, and the one in use, or the overview's, mustn't be taken from
// it. The connection is only there while there's something to wait for.
//
// Every machine is asked again after anything drops, for as long as it owes
// an answer. That's safe: a machine runs an id once, however often it's sent.
import type { DashboardCommand, DashboardEvent, Machine } from "../protocol.js";
import type { ChannelMessage } from "../security/e2e.js";
import { PART_BYTES, type RunRecord, type RunState, SCRIPT_OP, isOver, parseRun } from "./protocol.js";

// "sending": it hasn't said yet that it has it. "refused": it never will.
export type Phase = "sending" | "refused" | RunState;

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
  loaded: boolean; // false: the machine has output that wasn't asked for
}

export interface Sent {
  id: string;
  name: string;
  language: string;
  minutes: number;
  system: boolean; // as SYSTEM, on Windows, rather than whoever is signed in
  at: number; // unix milliseconds
  script: string | null; // null for one that was only found on the machines
  mine: boolean;
  results: Result[];
  // Machines it was meant for too, once it's been seen on the first.
  rest: string[];
}

export interface RunnerState {
  sent: Sent[]; // the newest first
  looking: boolean; // asking the machines for earlier ones
}

export const NOTHING_SENT: RunnerState = { sent: [], looking: false };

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
  onChange: (state: RunnerState) => void;
}

export interface Order {
  name: string;
  language: string;
  minutes: number;
  system?: boolean;
  script: string;
  // Machine ids. With `first`, only that one gets it for now.
  machines: string[];
  first?: string;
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
}

interface Link {
  machineId: string;
  session: ScriptSession | null;
  accepted: boolean;
  elevated: boolean;
  asked: boolean; // for a fresh factor, for this link
  ready: boolean;
  sending: Promise<void>;
  receiving: Promise<void>;
}

// Kept of a machine's output here, as there.
const KEEP_CHARS = 256 * 1024;
const RETRY_BASE_MS = 1000;
const RETRY_MAX_MS = 30_000;
const IDLE_MS = 5000;
const STEP_UP_MS = 60_000;
// Under what the relay takes from one connection, over which it drops.
const BYTES_PER_SECOND = 512 * 1024;

const messageOf = (error: unknown): string => (error instanceof Error ? error.message : String(error));

export class ScriptRunner {
  private readonly jobs: Job[] = [];
  private readonly sent = new Map<string, Omit<Sent, "results">>();
  private readonly links = new Map<string, Link>();
  private readonly looking = new Set<string>();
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
      system: order.system === true,
      at: Date.now(),
      script: order.script,
      mine: true,
      rest: order.machines.filter((machine) => !now.includes(machine)),
    });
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
      if (job.id !== id || !this.isGoing(job)) continue;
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

  // Fetches the output the machines still have of an earlier one.
  read(id: string): void {
    for (const job of this.jobs) {
      if (job.id !== id || job.result.loaded || job.wanted) continue;
      job.wanted = true;
      const link = this.links.get(job.machineId);
      if (link?.ready === true) this.ask(link, job);
    }
    this.settle();
  }

  // Lets go of everything. Machines go on with what they have.
  close(): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
    this.hangUp();
  }

  private isGoing(job: Job): boolean {
    const { phase } = job.result;
    return phase === "sending" || phase === "waiting" || phase === "running";
  }

  private add(id: string, targets: readonly string[], machines: readonly Machine[]): void {
    for (const machineId of targets) {
      const machine = machines.find((candidate) => candidate.id === machineId);
      if (machine === undefined) continue;
      const job = this.job(id, machine);
      const link = this.links.get(machineId);
      if (link?.ready === true) this.ask(link, job);
    }
    this.publish();
    this.settle();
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
      },
      known: false,
      wanted: true,
      stopping: false,
      received: 0,
      decoder: new TextDecoder(),
    };
    this.jobs.push(job);
    return job;
  }

  // Has a connection, and a view of every machine that owes something, and
  // lets go of the others.
  private settle(): void {
    const wanted = new Set([...this.looking, ...this.jobs.filter((job) => job.wanted).map((job) => job.machineId)]);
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
      if (machine === undefined) this.refuse(id, "You no longer have access to this machine.");
      else this.setAway(id, true);
    }
    for (const id of [...this.links.keys()]) if (!wanted.has(id)) this.drop(id, true);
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
          const owing = new Set([...this.looking, ...this.jobs.filter((job) => job.wanted).map((job) => job.machineId)]);
          for (const id of owing) this.refuse(id, "This relay is too old for scripts: update it.");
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
      accepted: false,
      elevated: false,
      asked: false,
      ready: false,
      sending: Promise.resolve(),
      receiving: Promise.resolve(),
    };
    this.links.set(machine.id, link);
    const stillHere = (): boolean => this.links.get(machine.id) === link;
    this.options.start(machine).then(
      (session) => {
        if (!stillHere()) return;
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
      const header = { id, name, language, minutes, length: script.length, ...(sent.system && { account: "system" }) };
      this.say(link, SCRIPT_OP.run, header, script.subarray(0, PART_BYTES));
      for (let offset = PART_BYTES; offset < script.length; offset += PART_BYTES) {
        this.say(link, SCRIPT_OP.part, { id, offset }, script.subarray(offset, offset + PART_BYTES));
      }
    }
    if (job.stopping) this.say(link, SCRIPT_OP.stop, { id });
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
    const job = this.jobs.find((candidate) => candidate.id === header.id && candidate.machineId === link.machineId);
    if (job === undefined) return;
    if (op === SCRIPT_OP.state) {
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
      if (!job.known) job.result.phase = "refused";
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
    if (phase === "sending" || phase === "refused" || !isOver(phase) || job.received < length) return;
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
      if (this.jobs.some((job) => job.id === run.id && job.machineId === link.machineId)) continue;
      if (!this.sent.has(run.id)) {
        const { id, name, language, minutes, system, sent: at, mine } = run;
        this.sent.set(id, { id, name, language, minutes, system, at, mine, script: null, rest: [] });
      }
      const job = this.job(run.id, machine);
      this.take(job, run);
      job.wanted = false;
      job.result.loaded = isOver(run.state) && run.length === 0;
    }
  }

  private refuse(machineId: string, reason: string): void {
    this.looking.delete(machineId);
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
    const sent = [...this.sent.values()].map((one) => ({
      ...one,
      results: this.jobs.filter((job) => job.id === one.id).map((job) => ({ ...job.result })),
    }));
    sent.sort((a, b) => b.at - a.at);
    this.options.onChange({ sent, looking: this.looking.size > 0 });
  }
}
