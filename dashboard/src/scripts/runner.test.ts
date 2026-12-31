import { describe, expect, test } from "bun:test";

import type { DashboardCommand, DashboardEvent, Machine } from "../protocol.js";
import type { Copy, Handed } from "./copies.js";
import { PART_BYTES, SCRIPT_OP, parseRun } from "./protocol.js";
import { SIGNED_IN, SIGN_IN } from "../signIn.js";
import type { Waiting } from "./waiting.js";
import { type RunnerOptions, type RunnerState, NOTHING_SENT, ScriptRunner } from "./runner.js";

const machine = (id: string, overrides: Partial<Machine> = {}): Machine =>
  ({ id, name: id, hostname: id, online: true, singleView: false, owner: true, permissions: ["*", "*@*"], scripts: ["shell"], ...overrides }) as Machine;

// What the runner sends is spread out over a few milliseconds, more on a busy
// computer.
const settled = () => new Promise((resolve) => setTimeout(resolve, 25));

// A relay and its machines, as far as the runner sees them.
function world({
  confirms = true,
  elevated = true,
  numbers = true,
  hand,
  full = false,
}: { confirms?: boolean; elevated?: boolean; numbers?: boolean; hand?: RunnerOptions["hand"]; full?: boolean } = {}) {
  let hear: ((event: DashboardEvent) => void) | null = null;
  let cutOff: (() => void) | null = null;
  let asked = 0;
  let joins = 0;
  let state: RunnerState = NOTHING_SENT;
  const sent: { machine: string; op: number; header: Record<string, unknown>; data: string }[] = [];
  const other: string[] = [];
  const relay: string[] = []; // what waits there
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
    hand,
    leave: async (machineId, id, { script }, until) => {
      if (full) throw new Error("it takes no more");
      expect(until).toBeGreaterThan(Date.now() / 1000 + 3000);
      relay.push(`${machineId} ${id} ${script}`);
    },
    takeBack: async (machineId, id) => {
      relay.splice(0, relay.length, ...relay.filter((one) => !one.startsWith(`${machineId} ${id}`)));
    },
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
    relay,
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
    const header = { id, name: "Try", language: "shell", minutes: 10, account: "user", length: 7 };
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

  const when = { every: "days", hours: 6, days: [1, 2, 3, 4, 5, 6, 7], day: 1, hour: 3, minute: 0 } as const;
  const night = { name: "Backup", language: "shell", minutes: 10, account: "user", when: { ...when, days: [...when.days] }, catchUp: true };
  const kept = (id: string, more: object = {}) => ({ ...night, id, when, catch_up: true, paused: false, next: 5, ...more });

  test("a schedule goes to each machine, and says how it is there", async () => {
    const { runner, machines, take, answer, state } = world();
    const id = runner.schedule({ ...night, script: "x".repeat(PART_BYTES + 5), machines: ["a", "b"] }, machines);
    await new Promise((resolve) => setTimeout(resolve, 150)); // no faster than the relay takes it
    const said = take();
    expect(state().schedules[0]?.machines.map(({ busy, schedule }) => [busy, schedule])).toEqual([[true, null], [true, null]]);
    for (const name of ["a", "b"]) {
      const to = said.filter((one) => one.machine === name);
      expect(to.map(({ op, data }) => [op, data.length])).toEqual([[SCRIPT_OP.schedule, PART_BYTES], [SCRIPT_OP.part, 5]]);
    }
    expect(said[0]?.header).toEqual({ id, name: "Backup", language: "shell", minutes: 10, account: "user", length: PART_BYTES + 5, when, catch_up: true, paused: false });
    expect(id.length).toBeLessThanOrEqual(24);

    answer("a", SCRIPT_OP.scheduled, { id, last: true }, JSON.stringify([kept(id)]));
    answer("b", SCRIPT_OP.error, { id, message: "this machine has 20 schedules, and takes no more" });
    await settled();
    const [group] = state().schedules;
    expect(group?.schedule).toMatchObject({ id, name: "Backup", catchUp: true, next: 5, latest: null });
    expect(group?.machines.map(({ busy, message }) => [busy, message])).toEqual([
      [false, null],
      [false, "this machine has 20 schedules, and takes no more"],
    ]);

    // Changed, paused, and gone.
    runner.pause(id, true, ["a"], machines);
    await settled();
    expect(take()).toMatchObject([{ op: SCRIPT_OP.pause, header: { id, paused: true } }]);
    answer("a", SCRIPT_OP.scheduled, { id, last: true }, JSON.stringify([kept(id, { paused: true, next: null })]));
    await settled();
    expect(state().schedules[0]?.schedule).toMatchObject({ paused: true, next: null });
    runner.schedule({ ...night, id, script: "true", machines: ["b"], remove: ["a"] }, machines);
    await settled();
    expect(take().map(({ machine: to, op }) => [to, op]).sort()).toEqual([["a", SCRIPT_OP.unschedule], ["b", SCRIPT_OP.schedule]]);
    answer("a", SCRIPT_OP.scheduled, { id, last: true }, "[]");
    await settled();
    expect(state().schedules[0]?.machines.map(({ machineId, busy }) => [machineId, busy])).toEqual([["b", true]]);
    answer("b", SCRIPT_OP.scheduled, { id, last: true }, JSON.stringify([kept(id)]));
    await settled();
    expect(state().schedules[0]?.machines.map(({ machineId }) => machineId)).toEqual(["b"]);
  });

  test("a turn of one is found on every machine, and read", async () => {
    const { runner, machines, take, answer, state } = world();
    const run = { id: "one-202701010300", name: "Backup", language: "shell", state: "done", code: 0, sent: 5, length: 3, schedule: "one" };
    runner.find(run.id, machines);
    await settled();
    take();
    answer("a", SCRIPT_OP.listed, { id: "runs", last: true }, JSON.stringify([run, { ...run, id: "one-202612310300" }]));
    await settled();
    answer("b", SCRIPT_OP.listed, { id: "runs", last: true }, JSON.stringify([run]));
    await settled();
    const watch = { op: SCRIPT_OP.watch, header: { id: run.id, offset: 0 } };
    expect(take()).toMatchObject([{ machine: "a", ...watch }, { machine: "b", ...watch }]);
    expect(state().sent[0]).toMatchObject({ id: run.id, schedule: "one", results: [{ machineId: "a" }, { machineId: "b" }] });
  });

  test("schedules are found on one's own machines, and their scripts read", async () => {
    const { runner, machines, take, answer, state, cutOff } = world();
    runner.findSchedules([...machines, machine("theirs", { owner: false, permissions: ["scripts.run@user"] }), machine("off", { online: false })]);
    await settled();
    expect(take().map(({ machine: to, op }) => [to, op])).toEqual([["a", SCRIPT_OP.schedules], ["b", SCRIPT_OP.schedules]]);
    expect(state()).toMatchObject({ looking: true, asked: true });
    answer("a", SCRIPT_OP.scheduled, { id: "schedules", last: false }, JSON.stringify([kept("one")]));
    answer("a", SCRIPT_OP.scheduled, { id: "schedules", last: true }, JSON.stringify([kept("two", { name: "Another" })]));
    answer("b", SCRIPT_OP.scheduled, { id: "schedules", last: true }, JSON.stringify([kept("one")]));
    await settled();
    expect(state().looking).toBe(false);
    expect(state().schedules.map(({ id, machines: on }) => [id, on.length])).toEqual([["two", 1], ["one", 2]]);

    const script = runner.scriptOf("one", "a");
    await settled();
    answer("a", SCRIPT_OP.text, { id: "one", offset: 0, length: 7 }, "echo");
    await settled();
    // Half of it, and then the link drops: it's read again from the start.
    cutOff();
    await new Promise((resolve) => setTimeout(resolve, 1050));
    answer("a", SCRIPT_OP.text, { id: "one", offset: 0, length: 7 }, "echo hi");
    expect(await script).toBe("echo hi");

    // One that's gone from the machine since is gone here too.
    runner.findSchedules([machines[0]!]);
    await settled();
    answer("a", SCRIPT_OP.scheduled, { id: "schedules", last: true }, "[]");
    await settled();
    expect(state().schedules.map(({ id, machines: on }) => [id, on.map(({ machineId }) => machineId)])).toEqual([["one", ["b"]]]);
  });
});

describe("copies on the relay", () => {
  const copy = (machineId: string, id: string, output: string | Error, more: object = {}): Copy => {
    const run = { id, name: "Nightly", state: "done", code: 3, sent: 5, length: 9, from: 0, mine: true, ...more };
    return {
      machineId,
      run: parseRun(run)!,
      read: async () => {
        if (output instanceof Error) throw output;
        return new TextEncoder().encode(output);
      },
    };
  };

  test("each machine is handed a key of its own, for what's sent and what's scheduled", async () => {
    const handed = (id: string): Handed => ({ key: `for ${id}`, sealed: "s" });
    const { runner, machines, order, take } = world({ hand: async (id) => handed(id) });
    runner.run({ ...order, machines: ["a", "b"] }, machines);
    const when = { every: "days", days: [1], hour: 3, minute: 0 } as never;
    runner.schedule({ ...order, account: "user", when, catchUp: true, machines: ["a"] }, machines);
    await settled();
    const got = take().map(({ machine: to, op, header }) => [to, op, header.copy]);
    expect(got).toContainEqual(["a", SCRIPT_OP.run, handed("a")]);
    expect(got).toContainEqual(["b", SCRIPT_OP.run, handed("b")]);
    expect(got).toContainEqual(["a", SCRIPT_OP.schedule, handed("a")]);
  });

  test("a script is sent without one rather than not at all", async () => {
    const { runner, machines, order, take } = world({ hand: () => Promise.reject(new Error("no relay")) });
    runner.run({ ...order, machines: ["a"] }, machines);
    await settled();
    const [sent] = take();
    expect(sent?.op).toBe(SCRIPT_OP.run);
    expect(sent?.header).not.toHaveProperty("copy");
  });

  test("an earlier one is read without its machine", async () => {
    const { runner, state, result, other } = world();
    const off = [machine("a", { online: false }), machine("b", { online: false })];
    runner.showCopies([copy("a", "x", "it failed"), copy("gone", "x", "?"), copy("b", "x", "", { length: 0 })], off);
    expect(state().sent).toMatchObject([{ id: "x", name: "Nightly", script: null, copied: true }]);
    expect(result("a")).toMatchObject({ phase: "done", code: 3, loaded: false, output: "" });
    expect(result("b")).toMatchObject({ loaded: true });
    runner.read("x");
    await settled();
    expect(result("a")).toMatchObject({ loaded: true, output: "it failed", cut: false });
    expect(other).toEqual([]);

    runner.forgetCopies("x");
    expect(state().sent).toEqual([]);
  });

  test("one that's waited for comes from the relay once its machine is gone", async () => {
    const { runner, machines, order, say, answer, result, take } = world();
    const id = runner.run({ ...order, machines: ["a", "b"] }, machines);
    await settled();
    answer("a", SCRIPT_OP.state, { id, state: "running", length: 0, from: 0 });
    answer("a", SCRIPT_OP.output, { id, offset: 0 }, "it ");
    answer("b", SCRIPT_OP.state, { id, state: "running", length: 0, from: 0 });
    await settled();
    // Both still talk to us: they'll say the rest themselves.
    runner.showCopies([copy("b", id, "a copy")], machines);
    await settled();
    expect(result("b")).toMatchObject({ phase: "running", output: "" });

    const off = machine("a", { online: false });
    say({ type: "machine_updated", machine: off });
    await settled();
    expect(result("a")).toMatchObject({ phase: "running", away: true });
    runner.showCopies([copy("a", id, "it failed", { from: 4 })], [off, machine("b")]);
    await settled();
    expect(result("a")).toMatchObject({ phase: "done", away: false, output: "it failed", loaded: true, cut: true });

    // Back again, it isn't asked for what's here.
    take();
    say({ type: "machine_updated", machine: machine("a") });
    await settled();
    expect(take().filter(({ machine: to }) => to === "a")).toEqual([]);
    runner.forgetCopies(id);
    expect(result("a")).toMatchObject({ output: "it failed" });
  });

  test("the machine is asked for one that can't be read", async () => {
    const { runner, machines, result, take, answer } = world();
    const lost = [copy("a", "x", new Error("not found"))];
    runner.showCopies(lost, machines);
    // Not by itself: that can take a code.
    runner.readCopies("x");
    await settled();
    expect(take()).toEqual([]);
    runner.showCopies(lost, machines);
    runner.read("x");
    await settled();
    expect(take()).toMatchObject([{ machine: "a", op: SCRIPT_OP.watch, header: { id: "x", offset: 0 } }]);
    answer("a", SCRIPT_OP.state, { id: "x", state: "done", code: 3, length: 4, from: 0 });
    answer("a", SCRIPT_OP.output, { id: "x", offset: 0 }, "here");
    await settled();
    expect(result("a")).toMatchObject({ loaded: true, output: "here" });
  });

  const waits = (machineId: string, id: string, more: Partial<Waiting> = {}): Waiting => {
    const run = parseRun({ id, name: "Tidy up", language: "shell", state: "waiting", sent: 5 });
    return { machineId, id, run, until: 2_000_000_000, problem: null, ...more };
  };

  test("one for a machine that's off waits on the relay, until it has it", async () => {
    const { runner, machines, order, take, answer, say, result, relay } = world();
    machines[1] = machine("b", { online: false });
    const id = runner.run({ ...order, machines: ["a", "b"], wait: 3600 }, machines);
    await settled();
    expect(relay).toEqual([`b ${id} echo hi`]);
    expect(result("b")).toMatchObject({ phase: "left", away: false });
    expect(take().map((sent) => sent.machine)).toEqual(["a"]);
    runner.showWaiting([waits("b", id)], machines);
    expect(result("b")).toMatchObject({ phase: "left", until: 2_000_000_000 });

    // It's back, and the relay doesn't have it any more.
    machines[1] = machine("b");
    say({ type: "machine_updated", machine: machines[1] });
    runner.showWaiting([], machines);
    await settled();
    expect(result("b")?.phase).toBe("taken");
    expect(take().filter((sent) => sent.machine === "b")).toMatchObject([{ op: SCRIPT_OP.watch, header: { id, offset: 0 } }]);
    answer("b", SCRIPT_OP.state, { id, state: "done", code: 0, length: 3, from: 0 });
    answer("b", SCRIPT_OP.output, { id, offset: 0 }, "hi\n");
    await settled();
    expect(result("b")).toMatchObject({ phase: "done", output: "hi\n", loaded: true });
    runner.close();
  });

  test("one that's left while the relay is asked isn't gone from it", async () => {
    const { runner, order, result } = world();
    const off = [machine("a", { online: false })];
    const before = runner.left();
    runner.run({ ...order, machines: ["a"], wait: 3600 }, off);
    await settled();
    runner.showWaiting([], off, before);
    expect(result("a")?.phase).toBe("left");
    runner.showWaiting([], off, runner.left());
    expect(result("a")?.phase).toBe("taken");
    runner.close();
  });

  test("nobody is asked for a code for one they left earlier", async () => {
    const { runner, machines, state, take, asked, result } = world({ elevated: false });
    runner.showWaiting([waits("a", "x")], [machine("a", { online: false })]);
    expect(state().sent).toMatchObject([{ id: "x", name: "Tidy up", at: 5, script: null }]);
    runner.showWaiting([], machines);
    await settled();
    expect([asked(), take()]).toEqual([0, []]);
    expect(result("a")).toMatchObject({ phase: "taken", loaded: false });
    // Its copy says how it went; or the machine, once they ask.
    const run = parseRun({ id: "x", state: "done", code: 2, length: 4, from: 0 });
    if (run === null) throw new Error("not a run");
    runner.showCopies([{ machineId: "a", run, read: async () => new TextEncoder().encode("oh\n") }], machines);
    await settled();
    expect(result("a")).toMatchObject({ phase: "done", code: 2, output: "oh\n" });
    runner.close();
  });

  test("the machine is asked for one that was left, with a code", async () => {
    const { runner, machines, take, asked } = world({ elevated: false });
    runner.showWaiting([waits("a", "x")], [machine("a", { online: false })]);
    runner.showWaiting([], machines);
    await settled();
    runner.read("x");
    await settled();
    expect(asked()).toBe(1);
    expect(take()).toMatchObject([{ machine: "a", op: SCRIPT_OP.watch, header: { id: "x" } }]);
    runner.close();
  });

  test("one that waits is taken back, and one that came to nothing says why", async () => {
    const { runner, order, relay, result, state } = world();
    const off = [machine("a", { online: false }), machine("b", { online: false })];
    const id = runner.run({ ...order, machines: ["a", "b"], wait: 3600 }, off);
    await settled();
    runner.showWaiting([waits("a", id, { problem: "expired" }), waits("b", id)], off);
    expect(result("a")).toMatchObject({ phase: "refused", message: "It wasn't back in time." });
    runner.stop(id);
    await settled();
    expect(result("b")?.phase).toBe("stopped");
    expect(relay).toEqual([`a ${id} echo hi`]);
    expect(state().sent[0]?.copied).toBe(true);
    runner.forgetCopies(id);
    await settled();
    expect(relay).toEqual([]);
    expect(state().sent[0]?.results.map(({ machineId }) => machineId)).toEqual(["b"]);
    runner.close();
  });

  test("one that can't be left says so", async () => {
    const { runner, order, result } = world({ full: true });
    runner.run({ ...order, machines: ["a"], wait: 3600 }, [machine("a", { online: false })]);
    await settled();
    expect(result("a")).toMatchObject({ phase: "refused", message: "it takes no more" });
    runner.close();
  });
});

describe("as an account that takes its password", () => {
  const takes = { owner: false, permissions: ["scripts.run@password", "scripts.wait"] };

  test("each machine that takes it checks it first", async () => {
    const { runner, machines, order, take, answer, result } = world();
    Object.assign(machines[0]!, takes);
    const kim = { ...order, account: "account:Kim" as const, password: "secret" };
    const id = runner.run({ ...kim, machines: ["a", "b"] }, machines);
    await settled();
    // The other one lets them without.
    expect(take().map(({ machine, op, header, data }) => [machine, op, header.id, header.account, data]).sort()).toEqual([
      ["a", SIGN_IN, id, "account:Kim", "secret"],
      ["b", SCRIPT_OP.run, id, "account:Kim", "echo hi"],
    ]);
    answer("a", SIGNED_IN, { id, account: "account:kim", problem: null });
    await settled();
    expect(take()).toMatchObject([{ machine: "a", op: SCRIPT_OP.run, header: { id, account: "account:kim" }, data: "echo hi" }]);
    expect(result("a")?.phase).toBe("sending");
    runner.close();
  });

  test("a wrong one is that machine's answer, and one that's off isn't left any", async () => {
    const { runner, machines, order, take, answer, result, relay } = world();
    for (const each of machines) Object.assign(each, takes);
    machines[1]!.online = false;
    const id = runner.run({ ...order, account: "account:kim", password: "nope", machines: ["a", "b"], wait: 3600 * 2 }, machines);
    await settled();
    answer("a", SIGNED_IN, { id, account: "account:kim", problem: "that password is wrong" });
    await settled();
    expect(take().map(({ machine, op }) => [machine, op])).toEqual([["a", SIGN_IN]]);
    expect(result("a")).toMatchObject({ phase: "refused", message: "That password is wrong." });
    expect(result("b")).toMatchObject({ phase: "refused" });
    expect(relay).toEqual([]);
    runner.close();
  });

  test("it's kept for the rest until they've had it, and asked again on another connection", async () => {
    const { runner, machines, order, take, answer } = world();
    for (const each of machines) Object.assign(each, takes);
    const id = runner.run({ ...order, account: "account:kim", password: "secret", machines: ["a", "b"], first: "a" }, machines);
    await settled();
    answer("a", SIGNED_IN, { id, account: "account:kim" });
    await settled();
    answer("a", SCRIPT_OP.state, { id, state: "done", code: 0, length: 0, from: 0 });
    await settled();
    take();
    runner.runRest(id, machines);
    await settled();
    expect(take()).toMatchObject([{ machine: "b", op: SIGN_IN, data: "secret" }]);
    // Stopped meanwhile: it isn't run however that's answered.
    answer("b", SCRIPT_OP.error, { id, message: "stopped" });
    answer("b", SIGNED_IN, { id, account: "account:kim" });
    await settled();
    expect(take()).toEqual([]);
    runner.close();
  });
});
