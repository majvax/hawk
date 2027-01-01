// Shells on the machine, the dashboard's side (agent/windows/service/shell.hpp has
// the machine's, and the message table). Output is acknowledged once the
// terminal has written it, which is what keeps the machine sending: it holds
// back past 256 KB unacknowledged. A shell outlives its view: the machine
// keeps it running for a while, and it's attached to again when the view is
// back, or from another device. On a machine too old for that, it ends with
// the view.

import type { Account } from "../accounts.js";
import { SIGNED_IN, type SignIn, SignIns } from "../signIn.js";
import { choiceName, parseChoices, shellName, type ShellChoice, type ShellChoices } from "./shellChoices.js";

export const SHELL_OP = {
  open: 1,
  input: 2,
  resize: 3,
  ack: 4,
  close: 5,
  list: 6,
  attach: 7,
  opened: 17,
  output: 18,
  exited: 19,
  error: 20,
  choices: 21,
  attached: 22,
  detached: 23,
} as const;

// The most bytes of input in one message; a large paste goes in several.
const INPUT_CHUNK = 16 * 1024;

// away: running on the machine without us. elsewhere: open in another tab or
// on another device.
export type ShellState = "opening" | "open" | "away" | "elsewhere" | "exited" | "failed";

export interface ShellInfo {
  id: string;
  title: string;
  account: Account; // as whom it runs
  state: ShellState;
  code: number | null; // the exit code, once exited
  message: string | null; // why it failed, or ended
}

// Where a shell's output goes: the terminal showing it.
export interface OutputSink {
  // `written` is called once the terminal has taken the bytes.
  write: (data: Uint8Array, written: () => void) => void;
  // What follows is the shell's past, drawn for a terminal of this size: it
  // starts empty, and keeps the size until `restored`.
  restore: (cols: number, rows: number) => void;
  restored: () => void;
}

export type ShellSender = (op: number, header: object, data?: Uint8Array) => boolean;

interface Shell extends ShellInfo {
  received: number; // output bytes the terminal has written
  expected: number; // the offset of the next output chunk
  pending: Uint8Array[]; // output that arrived before a terminal was attached
  sink: OutputSink | null;
  // Its past is being written: how many bytes that is, and for what size.
  restoring: { length: number; cols: number; rows: number } | null;
  lost: boolean; // shown as ended only because the view did
}

interface ReplyHeader {
  id?: string;
  offset?: number;
  code?: number;
  message?: string;
  cols?: number;
  rows?: number;
  length?: number;
}

export class ShellManager {
  private readonly shells = new Map<string, Shell>();
  private sender: ShellSender | null = null;
  private opened = 0;
  private choices: ShellChoices | null = null;
  private keeps = false; // the machine keeps shells running, it said
  private readonly signIns = new SignIns((op, header, data) => this.send(op, header, data));

  constructor(private readonly onChange: () => void) {}

  // A sender while the view is secured, null once it isn't. The shells wait
  // for the next one, if the machine keeps them; it's asked for its list
  // then (requestChoices), and they're attached to again.
  attach(sender: ShellSender | null): void {
    this.sender = sender;
    if (sender === null) {
      this.signIns.drop();
      this.choices = null;
      for (const shell of this.shells.values()) {
        // Away too: it may drop again before the machine answered.
        if (shell.state === "opening" || shell.state === "open" || shell.state === "away") {
          shell.lost = true;
          shell.restoring = null;
          shell.state = this.keeps ? "away" : "exited";
          shell.message = this.keeps ? null : "the connection to the machine dropped";
        }
      }
    }
    this.onChange();
  }

  // The view is there, but terminals aren't, or not for us any more: the
  // machine has ended what we had, and nothing comes back.
  turnedOff(): void {
    this.attach(null);
    for (const shell of this.shells.values()) {
      if (shell.state !== "away" && shell.state !== "elsewhere" && !shell.lost) continue;
      shell.lost = false;
      shell.state = "exited";
      shell.message = "Terminals were turned off for you here, which ended it.";
    }
    this.onChange();
  }

  get connected(): boolean {
    return this.sender !== null;
  }

  // What the machine offers; null until it answers, which one that's too
  // old to have a choice never does.
  get offered(): ShellChoices | null {
    return this.choices;
  }

  // Asks for it again: people sign in and out. Only once the terminal is
  // shown, since the relay logs the first message as a shell being used.
  requestChoices(): void {
    this.send(SHELL_OP.list, { id: "list" });
  }

  // It's offered from then on, for as long as the view is there.
  readonly signIn: SignIn = async (account, password) => {
    const known = await this.signIns.ask(account, password);
    this.requestChoices();
    return known;
  };

  snapshot(): ShellInfo[] {
    return [...this.shells.values()].map(({ id, title, account, state, code, message }) => ({
      id,
      title,
      account,
      state,
      code,
      message,
    }));
  }

  // Opens a shell of `cols` x `rows`; returns its id, or null with no view.
  // With no `choice`, it's the machine's own command.
  open(cols: number, rows: number, choice: ShellChoice | null = null): string | null {
    if (this.sender === null) return null;
    const id = crypto.randomUUID();
    const name = choice === null || this.choices === null ? "Shell" : choiceName(choice, this.choices);
    this.add(id, name, choice?.account ?? "user", "opening");
    const picked = choice === null ? {} : { ...choice, bits: choice.bits ?? undefined };
    if (!this.send(SHELL_OP.open, { id, cols, rows, ...picked, keep: true })) this.shells.delete(id);
    this.onChange();
    return this.shells.has(id) ? id : null;
  }

  private add(id: string, name: string, account: Account, state: ShellState): Shell {
    this.opened += 1;
    const shell: Shell = {
      id,
      title: `${name} ${this.opened}`,
      account,
      state,
      code: null,
      message: null,
      received: 0,
      expected: 0,
      pending: [],
      sink: null,
      restoring: null,
      lost: false,
    };
    this.shells.set(id, shell);
    return shell;
  }

  // Takes a shell that's open elsewhere.
  takeOver(id: string): void {
    if (this.shells.get(id)?.state === "elsewhere") this.send(SHELL_OP.attach, { id });
  }

  // Back to the shells the machine kept: ours, and any this account left
  // from somewhere else.
  private rejoin(choices: ShellChoices): void {
    for (const running of choices.running) {
      let shell = this.shells.get(running.id);
      if (shell === undefined) {
        const state = running.attached ? "elsewhere" : "away";
        shell = this.add(running.id, shellName(running.name, running.bits), running.account, state);
        shell.lost = !running.attached;
      }
      if (shell.lost) {
        shell.lost = false;
        shell.state = "away";
        shell.message = null;
        this.send(SHELL_OP.attach, { id: shell.id });
      }
    }
    const running = new Set(choices.running.map(({ id }) => id));
    for (const shell of this.shells.values()) {
      if (running.has(shell.id)) continue;
      if (shell.state === "away" || shell.state === "elsewhere") {
        shell.lost = false;
        shell.state = "exited";
        shell.message = "The shell has ended.";
      }
    }
  }

  input(id: string, text: string): void {
    const shell = this.shells.get(id);
    // While its past is written, this is the terminal answering questions
    // that were asked, and answered, back then.
    if (shell?.state !== "open" || shell.restoring !== null) return;
    const bytes = new TextEncoder().encode(text);
    for (let offset = 0; offset < bytes.length; offset += INPUT_CHUNK) {
      this.send(SHELL_OP.input, { id }, bytes.subarray(offset, offset + INPUT_CHUNK));
    }
  }

  resize(id: string, cols: number, rows: number): void {
    const shell = this.shells.get(id);
    if (shell === undefined || shell.restoring !== null) return;
    if (shell.state === "open" || shell.state === "opening") this.send(SHELL_OP.resize, { id, cols, rows });
  }

  // Closes it on the machine (killing what it started) and forgets it.
  close(id: string): void {
    const shell = this.shells.get(id);
    if (shell === undefined) return;
    if (shell.state !== "exited" && shell.state !== "failed") this.send(SHELL_OP.close, { id });
    this.shells.delete(id);
    this.onChange();
  }

  // The terminal showing this shell, or null when it goes away. Output
  // that arrived meanwhile is written to the new one first.
  setSink(id: string, sink: OutputSink | null): void {
    const shell = this.shells.get(id);
    if (shell === undefined) return;
    shell.sink = sink;
    if (sink === null) return;
    if (shell.restoring !== null) sink.restore(shell.restoring.cols, shell.restoring.rows);
    const pending = shell.pending;
    shell.pending = [];
    for (const data of pending) this.deliver(shell, data);
  }

  // The view moved to another machine, or closed. The machine keeps the
  // shells or not, as it's set to; only `close` ends one for good.
  leave(): void {
    this.signIns.drop();
    this.shells.clear();
    this.sender = null;
  }

  handle(op: number, rawHeader: unknown, data: Uint8Array): void {
    if (op === SHELL_OP.choices) {
      try {
        const choices = parseChoices(JSON.parse(new TextDecoder().decode(data)));
        if (choices === null) return;
        this.choices = choices;
        this.keeps = choices.keepMinutes > 0;
        this.rejoin(choices);
      } catch {
        return; // not a list
      }
      this.onChange();
      return;
    }
    if (op === SIGNED_IN) {
      this.signIns.handle(rawHeader);
      return;
    }
    const header = (typeof rawHeader === "object" && rawHeader !== null ? rawHeader : {}) as ReplyHeader;
    const shell = this.shells.get(header.id ?? "");
    if (shell === undefined) return;
    if (op === SHELL_OP.opened) {
      shell.state = "open";
    } else if (op === SHELL_OP.attached) {
      shell.state = "open";
      shell.lost = false;
      shell.message = null;
      shell.received = 0;
      shell.expected = 0;
      shell.pending = [];
      shell.restoring = { length: header.length ?? 0, cols: header.cols ?? 80, rows: header.rows ?? 24 };
      shell.sink?.restore(shell.restoring.cols, shell.restoring.rows);
      this.checkRestored(shell);
    } else if (op === SHELL_OP.detached) {
      shell.state = "elsewhere";
      shell.restoring = null;
    } else if (op === SHELL_OP.output) {
      // Anything but the next chunk would garble the screen; it can't
      // happen with an honest relay, which never reorders a queue.
      if (header.offset !== shell.expected) return;
      shell.expected += data.length;
      if (shell.sink === null) shell.pending.push(data);
      else this.deliver(shell, data);
      return; // nothing the panel shows changed
    } else if (op === SHELL_OP.exited) {
      shell.state = "exited";
      shell.code = header.code ?? null;
    } else if (op === SHELL_OP.error) {
      shell.state = shell.state === "opening" ? "failed" : "exited";
      shell.message = header.message ?? "the machine refused";
    }
    this.onChange();
  }

  private checkRestored(shell: Shell): void {
    if (shell.restoring === null || shell.received < shell.restoring.length) return;
    shell.restoring = null;
    shell.sink?.restored();
  }

  private deliver(shell: Shell, data: Uint8Array): void {
    shell.sink?.write(data, () => {
      shell.received += data.length;
      this.checkRestored(shell);
      if (shell.state === "open") this.send(SHELL_OP.ack, { id: shell.id, received: shell.received });
    });
  }

  private send(op: number, header: object, data?: Uint8Array): boolean {
    return this.sender?.(op, header, data) ?? false;
  }
}
