import { describe, expect, test } from "bun:test";

import { accountLabel, asWhom, named } from "../accounts.js";
import { automaticChoice, choiceName, describeMinutes, parseChoices, settleChoice, withAnotherShell, type ShellChoices } from "./shellChoices.js";
import { SIGNED_IN, SIGN_IN } from "../signIn.js";
import { type OutputSink, SHELL_OP, ShellManager } from "./shellSessions.js";

const both: ShellChoices = {
  accounts: [
    { id: "user", name: "PC\\ana" },
    { id: "account:web", name: "web" },
    { id: "system", name: "SYSTEM" },
  ],
  shells: [
    { id: "default", name: "Machine's default", accounts: ["user"], bits: [] },
    { id: "powershell", name: "Windows PowerShell", accounts: ["user", "account:web", "system"], bits: [64, 32] },
    { id: "cmd", name: "Command Prompt", accounts: ["user", "system"], bits: [64, 32] },
  ],
  running: [],
  keepMinutes: 480,
};
// Nobody is signed in, and the owner may use SYSTEM.
const signedOut: ShellChoices = {
  accounts: [
    { id: "user", name: null },
    { id: "system", name: "SYSTEM" },
  ],
  shells: [{ id: "cmd", name: "Command Prompt", accounts: ["system"], bits: [64, 32] }],
  running: [],
  keepMinutes: 480,
};

describe("shell choices", () => {
  test("the machine's list is checked", () => {
    expect(parseChoices({ ...both, keep_minutes: 480 })).toEqual(both);
    expect(parseChoices({ shells: [] })).toEqual({ accounts: [], shells: [], running: [], keepMinutes: 0 });
    expect(parseChoices({ shells: "cmd" })).toBeNull();
    expect(parseChoices(null)).toBeNull();
    // What a newer machine may add is left out, not misread.
    const odd = { id: "x", name: "X", accounts: ["guest"], bits: [64] };
    const accounts = [{ id: "guest", name: "x" }, { id: "account:", name: "" }, { id: "account:web" }];
    expect(parseChoices({ accounts, shells: [odd, { id: "y" }] })).toMatchObject({
      accounts: [{ id: "account:web", name: null }],
      shells: [],
    });
  });

  test("the last pick is kept while the machine offers it", () => {
    const pick = { shell: "cmd", account: "system", bits: 32 } as const;
    expect(settleChoice(pick, both)).toEqual(pick);
    expect(settleChoice({ ...pick, shell: "pwsh" }, both)).toEqual({ shell: "default", account: "user", bits: null });
    expect(settleChoice(null, both)).toEqual({ shell: "default", account: "user", bits: null });
    expect(settleChoice(null, { ...signedOut, shells: [] })).toBeNull();
  });

  test("with nobody signed in, SYSTEM is all there is", () => {
    expect(settleChoice({ shell: "cmd", account: "user", bits: 64 }, signedOut)?.account).toBe("system");
  });

  test("whoever can't have this shell is shown with one they can have", () => {
    const names = (shell: string) => withAnotherShell(shell, both).map((other) => `${other.account} in ${other.shell.name}`);
    expect(names("default").at(-1)).toBe("system in Windows PowerShell");
    expect(names("powershell")).toEqual([]);
  });

  test("a shell that opens by itself is never SYSTEM", () => {
    const pick = { shell: "cmd", account: "system", bits: 32 } as const;
    expect(automaticChoice(pick, both)).toEqual({ shell: "cmd", account: "user", bits: 32 });
    expect(automaticChoice(pick, signedOut)).toBeNull();
  });

  test("nor somebody's, unless it was picked before or is the only one", () => {
    const people = (...names: string[]): ShellChoices => ({
      ...signedOut,
      accounts: [{ id: "user", name: null }, ...names.map((name) => ({ id: named(name), name }))],
      shells: [{ id: "login", name: "bash", accounts: names.map(named), bits: [] }],
    });
    const as = (name: string) => ({ shell: "login", account: named(name), bits: null });
    expect(automaticChoice(null, people("kim", "web"))).toBeNull();
    expect(automaticChoice(as("web"), people("kim", "web"))).toEqual(as("web"));
    expect(automaticChoice(null, people("web"))).toEqual(as("web"));
    expect(automaticChoice(as("gone"), people("kim", "web"))).toBeNull();
    // Not in the list, but they may name any.
    expect(automaticChoice(as("gone"), people("kim", "web"), true)).toEqual(as("gone"));
  });

  test("accounts are called what the machine calls them", () => {
    expect(both.accounts.map(({ id }) => accountLabel(id, both.accounts))).toEqual(["Signed-in user (PC\\ana)", "web", "SYSTEM"]);
    expect([accountLabel("user", signedOut.accounts), accountLabel(named("CORP\\kim"), [])]).toEqual(["Signed-in user", "CORP\\kim"]);
    expect([asWhom("user", "cmd"), asWhom("system", "shell"), asWhom(named("web"), "shell")]).toEqual(["", " as root", " as web"]);
  });

  test("32-bit is said, 64 isn't", () => {
    expect(choiceName({ shell: "cmd", account: "user", bits: 32 }, both)).toBe("Command Prompt (32-bit)");
    expect(choiceName({ shell: "cmd", account: "user", bits: 64 }, both)).toBe("Command Prompt");
  });
});

describe("shell sessions", () => {
  const setup = () => {
    const sent: { op: number; header: Record<string, unknown> }[] = [];
    const manager = new ShellManager(() => {});
    manager.attach((op, header) => {
      sent.push({ op, header: header as Record<string, unknown> });
      return true;
    });
    return { sent, manager };
  };
  const answer = (manager: ShellManager, choices: ShellChoices): void => {
    const { keepMinutes, ...rest } = choices;
    const text = JSON.stringify({ ...rest, keep_minutes: keepMinutes });
    manager.handle(SHELL_OP.choices, { id: "list" }, new TextEncoder().encode(text));
  };
  const none = new Uint8Array();
  const kept = (id: string, attached = false): ShellChoices => ({
    ...both,
    running: [{ id, name: "Command Prompt", account: "user", bits: 64, attached }],
  });
  // An open shell on a machine that keeps them.
  const opened = () => {
    const { sent, manager } = setup();
    answer(manager, both);
    const id = manager.open(80, 24, { shell: "cmd", account: "user", bits: 64 }) ?? "";
    manager.handle(SHELL_OP.opened, { id }, none);
    const resent: { op: number; header: Record<string, unknown> }[] = [];
    const reconnect = (): void => {
      manager.attach(null);
      manager.attach((op, header) => {
        resent.push({ op, header: header as Record<string, unknown> });
        return true;
      });
    };
    return { sent, resent, manager, id, reconnect };
  };
  const recorder = () => {
    const calls: string[] = [];
    const finish: (() => void)[] = [];
    const sink: OutputSink = {
      write: (data, written) => {
        calls.push(new TextDecoder().decode(data));
        finish.push(written);
      },
      restore: (cols, rows) => calls.push(`restore ${cols}x${rows}`),
      restored: () => calls.push("restored"),
    };
    return { calls, finish, sink };
  };

  test("a dropped connection leaves it running, and it's attached to again", () => {
    const { resent, manager, id, reconnect } = opened();
    reconnect();
    expect(manager.snapshot()[0]?.state).toBe("away");
    expect(resent).toEqual([]);
    // The machine may still count the old connection as having it.
    answer(manager, kept(id, true));
    expect(resent).toEqual([{ op: SHELL_OP.attach, header: { id } }]);
    manager.handle(SHELL_OP.attached, { id, cols: 80, rows: 24, length: 0 }, none);
    expect(manager.snapshot()).toMatchObject([{ id, state: "open", title: "Command Prompt 1" }]);
    // Asked again later, it isn't attached to twice.
    answer(manager, kept(id));
    expect(resent.length).toBe(1);
  });

  test("dropping again before the machine answered loses nothing", () => {
    const { resent, manager, id, reconnect } = opened();
    reconnect();
    answer(manager, kept(id));
    reconnect();
    answer(manager, kept(id));
    expect(resent.filter(({ op }) => op === SHELL_OP.attach).length).toBe(2);
  });

  test("one that isn't there any more has ended", () => {
    const { manager, reconnect } = opened();
    reconnect();
    answer(manager, both);
    expect(manager.snapshot()[0]?.state).toBe("exited");
  });

  test("a machine that doesn't keep them ends them with the view", () => {
    const { manager } = setup();
    const id = manager.open(80, 24) ?? "";
    manager.handle(SHELL_OP.opened, { id }, none);
    manager.attach(null);
    expect(manager.snapshot()[0]).toMatchObject({ state: "exited", message: "the connection to the machine dropped" });
  });

  test("terminals turned off for them end theirs, and nothing is said to come back", () => {
    const { manager } = opened();
    manager.turnedOff();
    expect(manager.snapshot()[0]).toMatchObject({ state: "exited", message: "Terminals were turned off for you here, which ended it." });
    expect(manager.connected).toBe(false);
  });

  test("the past is written at its own size, and nothing is typed meanwhile", () => {
    const { resent, manager, id, reconnect } = opened();
    const { calls, finish, sink } = recorder();
    manager.setSink(id, sink);
    reconnect();
    answer(manager, kept(id));
    manager.handle(SHELL_OP.attached, { id, cols: 100, rows: 30, length: 4 }, none);
    manager.handle(SHELL_OP.output, { id, offset: 0 }, new TextEncoder().encode("past"));
    manager.input(id, "\x1b[?1;2c"); // the terminal answering a question from back then
    manager.resize(id, 100, 30);
    expect(resent.map(({ op }) => op)).toEqual([SHELL_OP.attach]);
    finish[0]?.();
    expect(calls).toEqual(["restore 100x30", "past", "restored"]);
    manager.input(id, "x");
    expect(resent.map(({ op }) => op)).toEqual([SHELL_OP.attach, SHELL_OP.ack, SHELL_OP.input]);
  });

  test("shells left from another device appear, past included", () => {
    const { sent, manager } = setup();
    answer(manager, kept("phone"));
    expect(sent).toEqual([{ op: SHELL_OP.attach, header: { id: "phone" } }]);
    manager.handle(SHELL_OP.attached, { id: "phone", cols: 40, rows: 20, length: 2 }, none);
    manager.handle(SHELL_OP.output, { id: "phone", offset: 0 }, new TextEncoder().encode("hi"));
    const { calls, sink } = recorder(); // the terminal mounts later
    manager.setSink("phone", sink);
    expect(calls).toEqual(["restore 40x20", "hi"]);
  });

  test("one that's open elsewhere is taken only when asked", () => {
    const { sent, manager } = setup();
    answer(manager, kept("tab", true));
    expect(sent).toEqual([]);
    expect(manager.snapshot()[0]?.state).toBe("elsewhere");
    manager.takeOver("tab");
    expect(sent).toEqual([{ op: SHELL_OP.attach, header: { id: "tab" } }]);
    manager.handle(SHELL_OP.attached, { id: "tab", cols: 80, rows: 24, length: 0 }, none);
    manager.handle(SHELL_OP.detached, { id: "tab" }, none);
    expect(manager.snapshot()[0]?.state).toBe("elsewhere");
    answer(manager, both); // closed there meanwhile
    expect(manager.snapshot()[0]?.state).toBe("exited");
  });

  test("leaving doesn't end them; closing does", () => {
    const { sent, manager, id } = opened();
    manager.close(id);
    expect(sent.at(-1)).toEqual({ op: SHELL_OP.close, header: { id } });
    const other = opened();
    const before = other.sent.length;
    other.manager.leave();
    expect(other.sent.length).toBe(before);
  });

  test("times are said plainly", () => {
    expect([480, 60, 90, 1].map(describeMinutes)).toEqual(["8 hours", "1 hour", "90 minutes", "1 minute"]);
  });

  test("connecting alone asks nothing: the relay would log a shell as used", () => {
    expect(setup().sent).toEqual([]);
  });

  test("the machine's list is asked for, and forgotten with the view", () => {
    const { sent, manager } = setup();
    manager.requestChoices();
    expect(sent).toEqual([{ op: SHELL_OP.list, header: { id: "list" } }]);
    answer(manager, both);
    expect(manager.offered).toEqual(both);
    manager.attach(null);
    expect(manager.offered).toBeNull();
  });

  test("an answer that isn't a list changes nothing", () => {
    const { manager } = setup();
    answer(manager, both);
    manager.handle(SHELL_OP.choices, { id: "list" }, new TextEncoder().encode("{"));
    manager.handle(SHELL_OP.choices, { id: "list" }, new TextEncoder().encode("{}"));
    expect(manager.offered).toEqual(both);
  });

  test("a pick goes with the request, and SYSTEM is marked", () => {
    const { sent, manager } = setup();
    answer(manager, both);
    manager.open(80, 24, { shell: "cmd", account: "system", bits: 32 });
    expect(sent[0]?.header).toMatchObject({ cols: 80, rows: 24, shell: "cmd", account: "system", bits: 32 });
    expect(manager.snapshot()[0]).toMatchObject({ title: "Command Prompt (32-bit) 1", account: "system" });
  });

  test("without one, the request is what older machines take", () => {
    const { sent, manager } = setup();
    const id = manager.open(80, 24);
    expect(sent).toEqual([{ op: SHELL_OP.open, header: { id, cols: 80, rows: 24, keep: true } }]);
    expect(manager.snapshot()[0]).toMatchObject({ title: "Shell 1", account: "user" });
  });
});

test("an account that's signed in to is offered from then on", async () => {
  const manager = new ShellManager(() => {});
  const asked: [number, { id?: string }][] = [];
  manager.attach((op, header) => asked.push([op, header]) > 0);
  const signingIn = manager.signIn("account:kim", "secret");
  expect(asked.map(([op]) => op)).toEqual([SIGN_IN]);
  manager.handle(SIGNED_IN, { id: asked[0]?.[1].id, account: "account:kim" }, new Uint8Array(0));
  expect(await signingIn).toBe("account:kim");
  expect(asked.map(([op]) => op)).toEqual([SIGN_IN, SHELL_OP.list]);
});
