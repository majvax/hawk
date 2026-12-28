import { describe, expect, test } from "bun:test";

import type { DashboardCommand, DashboardEvent, Machine } from "../protocol.js";
import { PART_BYTES, SCRIPT_OP } from "./protocol.js";
import { type RunnerState, NOTHING_SENT, ScriptRunner } from "./runner.js";

const machine = (id: string, overrides: Partial<Machine> = {}): Machine =>
  ({ id, name: id, hostname: id, online: true, singleView: false, role: "owner", scripts: ["shell"], ...overrides }) as Machine;

const settled = () => new Promise((resolve) => setTimeout(resolve, 5));

// A relay and its machines, as far as the runner sees them.
function world({ confirms = true, elevated = true, numbers = true } = {}) {
  let hear: ((event: DashboardEvent) => void) | null = null;
  let cutOff: (() => void) | null = null;
  let asked = 0;
  let joins = 0;
  let state: RunnerState = NOTHING_SENT;
  const sent: { machine: string; op: number; header: Record<string, unknown>; data: string }[] = [];
  const other: string[] = [];
  const machines = [machine("a"), machine("b")];
  const say = (event: object) => hear?.(event as DashboardEvent);
  const runner = new ScriptRunner({
    connect: (onEvent, onClose) => {
      [hear, cutOff] = [onEvent, onClose];
      queueMicrotask(() => say({ type: "snapshot", machines, numbers }));
      return {
        send: (command: DashboardCommand) => {
          if (command.type === "shell") {
            const [op, header, data] = JSON.parse(command.sealed) as [number, Record<string, unknown>, string];
            sent.push({ machine: command.deviceId, op, header, data });
            return true;
          }
          if (!("deviceId" in command)) return true;
          const { deviceId } = command;
          other.push(`${command.type} ${deviceId}`);
          if (command.type === "start_view") {
            queueMicrotask(() => {
              say({ type: "elevation", deviceId, elevated });
              say({ type: "view_accepted", deviceId, statement: `yes to ${command.join.statement}` });
            });
          }
          if (command.type === "elevate") queueMicrotask(() => say({ type: "elevation", deviceId, elevated: true }));
          return true;
        },
        close: () => other.push("closed"),
      };
    },
    start: async (target) => {
      if (target.id === "stranger") return { refused: "nobody vouched for it" };
      const statement = `join ${(joins += 1)}`;
      return {
        join: { statement, signature: "s" },
        isAnsweredBy: (answer) => answer === `yes to ${statement}`,
        accept: async () => {},
        sealShell: async (op, header, data) => JSON.stringify([op, header, new TextDecoder().decode(data)]),
        openShell: async (sealed) => {
          const [op, header, data] = JSON.parse(sealed) as [number, object, string];
          return { op, header, data: new TextEncoder().encode(data) };
        },
        abandon: () => {},
      };
    },
    stepUp: async () => {
      asked += 1;
      return confirms;
    },
    onChange: (next) => (state = next),
  });
  const answer = (deviceId: string, op: number, header: object, data = "") =>
    say({ type: "shell", deviceId, sealed: JSON.stringify([op, header, data]) });
  const order = { name: "Try", language: "shell", minutes: 10, script: "echo hi" };
  return {
    runner,
    machines,
    say,
    answer,
    order,
    other,
    asked: () => asked,
    cutOff: () => cutOff?.(),
    state: () => state,
    take: () => sent.splice(0),
    result: (id: string) => state.sent[0]?.results.find(({ machineId }) => machineId === id),
  };
}

describe("the script runner", () => {
  test("sends it to each machine and collects what they say", async () => {
    const { runner, machines, order, take, answer, result, other } = world();
    const id = runner.run({ ...order, machines: ["a", "b"] }, machines);
    await settled();
    const header = { id, name: "Try", language: "shell", minutes: 10, length: 7 };
    expect(take()).toEqual(["a", "b"].map((name) => ({ machine: name, op: SCRIPT_OP.run, header, data: "echo hi" })));
    expect(result("a")?.phase).toBe("sending");

    answer("a", SCRIPT_OP.state, { id, state: "running", length: 0, from: 0 });
    answer("a", SCRIPT_OP.output, { id, offset: 0 }, "hi\n");
    await settled();
    expect(result("a")).toMatchObject({ phase: "running", output: "hi\n", cut: false });
    expect(take()).toMatchObject([{ machine: "a", op: SCRIPT_OP.ack, header: { id, received: 3 } }]);
    // Over, but the end of its output is still on its way.
    answer("a", SCRIPT_OP.state, { id, state: "done", code: 0, length: 6, from: 0 });
    await settled();
    expect(other).not.toContain("stop_view a");
    answer("a", SCRIPT_OP.output, { id, offset: 3 }, "ho\n");
    await settled();
    expect(result("a")).toMatchObject({ phase: "done", code: 0, output: "hi\nho\n" });
    expect(other).toContain("stop_view a");
    expect(other).not.toContain("stop_view b");
    runner.close();
  });

  test("a long script goes in parts", async () => {
    const { runner, machines, order, take } = world();
    runner.run({ ...order, script: "x".repeat(PART_BYTES + 5), machines: ["a"] }, machines);
    await settled();
    await new Promise((resolve) => setTimeout(resolve, 60)); // paced
    expect(take().map(({ op, header, data }) => [op, header.offset, data.length])).toEqual([
      [SCRIPT_OP.run, undefined, PART_BYTES],
      [SCRIPT_OP.part, PART_BYTES, 5],
    ]);
    runner.close();
  });

  test("asks for a code once, and sends nothing without one", async () => {
    const refused = world({ elevated: false, confirms: false });
    refused.runner.run({ ...refused.order, machines: ["a", "b"] }, refused.machines);
    await settled();
    expect(refused.asked()).toBe(1);
    expect(refused.take()).toEqual([]);
    expect(refused.result("b")).toMatchObject({ phase: "refused", message: "It wasn't confirmed with a code." });
    refused.runner.close();

    const confirmed = world({ elevated: false });
    confirmed.runner.run({ ...confirmed.order, machines: ["a", "b"] }, confirmed.machines);
    await settled();
    expect(confirmed.asked()).toBe(1);
    expect(confirmed.take()).toHaveLength(2);
    confirmed.runner.close();
  });

  test("a machine that can't be trusted, or a relay that's too old, gets nothing", async () => {
    const { runner, machines, order, take, result } = world();
    machines.push(machine("stranger"));
    runner.run({ ...order, machines: ["stranger"] }, machines);
    await settled();
    expect(result("stranger")).toMatchObject({ phase: "refused", message: "nobody vouched for it" });
    runner.close();
    const old = world({ numbers: false });
    old.runner.run({ ...old.order, machines: ["a"] }, old.machines);
    await settled();
    expect(old.other).toEqual([]);
    expect(old.result("a")?.phase).toBe("refused");
    expect(take()).toEqual([]);
    old.runner.close();
  });

  test("picks up where it was when a machine comes back", async () => {
    const { runner, machines, order, take, say, answer, result } = world();
    const id = runner.run({ ...order, machines: ["a", "b"] }, machines);
    await settled();
    answer("a", SCRIPT_OP.state, { id, state: "running", length: 0, from: 0 });
    answer("a", SCRIPT_OP.output, { id, offset: 0 }, "one\n");
    await settled();
    take();
    for (const name of ["a", "b"]) {
      say({ type: "capture_ended", deviceId: name });
      say({ type: "machine_updated", machine: machine(name, { online: false }) });
    }
    await settled();
    expect(result("a")).toMatchObject({ phase: "running", away: true });
    for (const name of ["a", "b"]) say({ type: "machine_updated", machine: machine(name) });
    await settled();
    // b never said it had it, so it's sent again: the id has it run once.
    expect(take().map(({ machine: name, op, header }) => [name, op, header.offset])).toEqual([
      ["a", SCRIPT_OP.watch, 4],
      ["b", SCRIPT_OP.run, undefined],
    ]);
    // It printed more than it keeps meanwhile.
    answer("a", SCRIPT_OP.state, { id, state: "done", code: 1, length: 900, from: 890 });
    answer("a", SCRIPT_OP.output, { id, offset: 890 }, "the end.\n\n");
    await settled();
    expect(result("a")).toMatchObject({ phase: "done", code: 1, output: "the end.\n\n", cut: true, away: false });
    runner.close();
  });

  test("stops, and holds the rest back until the first has shown it", async () => {
    const { runner, machines, order, take, answer, state, result } = world();
    const id = runner.run({ ...order, machines: ["a", "b"], first: "a" }, machines);
    await settled();
    expect(take().map(({ machine: name }) => name)).toEqual(["a"]);
    expect(state().sent[0]?.rest).toEqual(["b"]);
    runner.runRest(id, machines);
    await settled();
    expect(take().map(({ machine: name }) => name)).toEqual(["b"]);
    expect(state().sent[0]?.rest).toEqual([]);
    runner.stop(id);
    await settled();
    expect(take().map(({ machine: name, op }) => [name, op])).toEqual([["a", SCRIPT_OP.stop], ["b", SCRIPT_OP.stop]]);
    answer("a", SCRIPT_OP.state, { id, state: "stopped", length: 0, from: 0 });
    await settled();
    expect(result("a")?.phase).toBe("stopped");
    runner.close();
  });

  test("finds what was sent earlier, and reads it when asked", async () => {
    const { runner, machines, take, answer, state, result } = world();
    runner.lookBack(machines);
    await settled();
    expect(state().looking).toBe(true);
    expect(take().map(({ op }) => op)).toEqual([SCRIPT_OP.runs, SCRIPT_OP.runs]);
    const run = { id: "old", name: "Before", language: "shell", minutes: 5, state: "done", code: 0, sent: 5, length: 3 };
    answer("a", SCRIPT_OP.listed, { id: "runs", last: true }, JSON.stringify([run, { nonsense: 1 }]));
    answer("b", SCRIPT_OP.listed, { id: "runs", last: true }, JSON.stringify([{ ...run, code: 2, length: 0 }]));
    await settled();
    expect(state().looking).toBe(false);
    expect(state().sent).toMatchObject([{ id: "old", name: "Before", script: null, at: 5 }]);
    expect([result("a")?.loaded, result("b")?.loaded]).toEqual([false, true]);
    runner.read("old");
    await settled();
    expect(take()).toMatchObject([{ machine: "a", op: SCRIPT_OP.watch, header: { id: "old", offset: 0 } }]);
    answer("a", SCRIPT_OP.state, { ...run, from: 0 });
    answer("a", SCRIPT_OP.output, { id: "old", offset: 0 }, "ok\n");
    await settled();
    expect(result("a")).toMatchObject({ loaded: true, output: "ok\n" });
    runner.close();
  });

  test("connects again by itself while a machine owes an answer", async () => {
    const { runner, machines, order, take, cutOff, result, other } = world();
    runner.run({ ...order, machines: ["a"] }, machines);
    await settled();
    take();
    cutOff();
    expect(result("a")?.away).toBe(true);
    await new Promise((resolve) => setTimeout(resolve, 1050));
    expect(take()).toMatchObject([{ machine: "a", op: SCRIPT_OP.run }]);
    expect(other.filter((said) => said === "start_view a")).toHaveLength(2);
    runner.close();
  });
});
