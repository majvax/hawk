import { describe, expect, test } from "bun:test";

import { automaticChoice, choiceName, parseChoices, settleChoice, type ShellChoices } from "./shellChoices.js";
import { SHELL_OP, ShellManager } from "./shellSessions.js";

const both: ShellChoices = {
  user: "PC\\ana",
  shells: [
    { id: "default", name: "Machine's default", accounts: ["user"], bits: [] },
    { id: "powershell", name: "Windows PowerShell", accounts: ["user", "system"], bits: [64, 32] },
    { id: "cmd", name: "Command Prompt", accounts: ["user", "system"], bits: [64, 32] },
  ],
};
// Nobody is signed in, and the owner may use SYSTEM.
const signedOut: ShellChoices = {
  user: null,
  shells: [{ id: "cmd", name: "Command Prompt", accounts: ["system"], bits: [64, 32] }],
};

describe("shell choices", () => {
  test("the machine's list is checked", () => {
    expect(parseChoices(both)).toEqual(both);
    expect(parseChoices({ shells: "cmd" })).toBeNull();
    expect(parseChoices(null)).toBeNull();
    // What a newer machine may add is left out, not misread.
    const odd = { id: "x", name: "X", accounts: ["guest"], bits: [64] };
    expect(parseChoices({ user: "u", shells: [odd, { id: "y" }] })).toEqual({ user: "u", shells: [] });
  });

  test("the last pick is kept while the machine offers it", () => {
    const pick = { shell: "cmd", account: "system", bits: 32 } as const;
    expect(settleChoice(pick, both)).toEqual(pick);
    expect(settleChoice({ ...pick, shell: "pwsh" }, both)).toEqual({ shell: "default", account: "user", bits: null });
    expect(settleChoice(null, both)).toEqual({ shell: "default", account: "user", bits: null });
    expect(settleChoice(null, { user: null, shells: [] })).toBeNull();
  });

  test("with nobody signed in, SYSTEM is all there is", () => {
    expect(settleChoice({ shell: "cmd", account: "user", bits: 64 }, signedOut)?.account).toBe("system");
  });

  test("a shell that opens by itself is never SYSTEM", () => {
    const pick = { shell: "cmd", account: "system", bits: 32 } as const;
    expect(automaticChoice(pick, both)).toEqual({ shell: "cmd", account: "user", bits: 32 });
    expect(automaticChoice(pick, signedOut)).toBeNull();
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
  const answer = (manager: ShellManager, choices: unknown): void =>
    manager.handle(SHELL_OP.choices, { id: "list" }, new TextEncoder().encode(JSON.stringify(choices)));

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
    expect(manager.offered).toEqual(both);
  });

  test("a pick goes with the request, and SYSTEM is marked", () => {
    const { sent, manager } = setup();
    answer(manager, both);
    manager.open(80, 24, { shell: "cmd", account: "system", bits: 32 });
    expect(sent[0]?.header).toMatchObject({ cols: 80, rows: 24, shell: "cmd", account: "system", bits: 32 });
    expect(manager.snapshot()[0]).toMatchObject({ title: "Command Prompt (32-bit) 1", system: true });
  });

  test("without one, the request is what older machines take", () => {
    const { sent, manager } = setup();
    const id = manager.open(80, 24);
    expect(sent).toEqual([{ op: SHELL_OP.open, header: { id, cols: 80, rows: 24 } }]);
    expect(manager.snapshot()[0]).toMatchObject({ title: "Shell 1", system: false });
  });
});
