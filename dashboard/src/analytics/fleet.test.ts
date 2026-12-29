import { describe, expect, test } from "bun:test";

import type { DashboardCommand, Machine } from "../protocol.js";
import { Fleet, type FleetState, type NumbersSession } from "./fleet.js";
import { METRICS_OP } from "./metrics.js";

const machine = (id: string, overrides: Partial<Machine> = {}): Machine =>
  ({ id, name: id, online: true, singleView: false, permissions: ["health.numbers"], ...overrides }) as Machine;

// Lets every promise that's ready run.
const settled = () => new Promise((resolve) => setTimeout(resolve, 0));

function fleet() {
  const sent: DashboardCommand[] = [];
  let state: FleetState = {};
  let joins = 0;
  const made = new Fleet({
    start: async (target) => {
      if (target.id === "stranger") return { refused: "nobody vouched for it" };
      joins += 1;
      const statement = `join ${joins}`;
      const session: NumbersSession = {
        join: { statement, signature: "s" },
        isAnsweredBy: (answer) => answer === `yes to ${statement}`,
        accept: async () => {},
        sealMetrics: async (op, header) => `${op} ${JSON.stringify(header)}`,
        openMetrics: async (sealed) => ({
          op: Number(sealed.split(" ")[0]),
          header: {},
          data: new TextEncoder().encode(sealed.slice(sealed.indexOf(" ") + 1)),
        }),
        abandon: () => {},
      };
      return session;
    },
    send: (command) => sent.push(command) > 0,
    admission: (target) => target.permissions.join(),
    onChange: (next) => (state = next),
    onSample: () => {},
  });
  const take = () => sent.splice(0).map((command) => ("sealed" in command ? `${command.type} ${command.deviceId} ${command.sealed}` : `${command.type} ${"deviceId" in command ? command.deviceId : ""}`));
  const accept = (deviceId: string, join: string, analytics = true) =>
    made.handle({ type: "view_accepted", deviceId, statement: `yes to ${join}`, signature: "s", wrappedKey: "", analytics } as never);
  return { made, sent, take, accept, state: () => state };
}

describe("the fleet", () => {
  test("asks only machines that can answer, and only while watched", async () => {
    const { made, take, sent } = fleet();
    made.connected(true);
    made.update(
      [machine("a"), machine("off", { online: false }), machine("shared", { permissions: ["screen.watch"] }), machine("once", { singleView: true }), machine("used")],
      "used",
    );
    await settled();
    expect(take()).toEqual([]);
    made.watch("1h");
    await settled();
    expect(sent).toMatchObject([{ type: "start_view", deviceId: "a", numbers: true }]);
    take();
    made.watch(null);
    expect(take()).toEqual(["stop_view a"]);
  });

  test("never asks through a relay that would capture every screen", async () => {
    const { made, take } = fleet();
    made.connected(false);
    made.update([machine("a")], null);
    made.watch("1h");
    await settled();
    expect(take()).toEqual([]);
    made.watch(null);
  });

  test("subscribes once accepted, and keeps what it's told", async () => {
    const { made, take, accept, state } = fleet();
    made.connected(true);
    made.update([machine("a")], null);
    made.watch("24h");
    await settled();
    take();
    // An answer to a request from before isn't one to this.
    accept("a", "join 0");
    await settled();
    expect(take()).toEqual([]);
    accept("a", "join 1");
    await settled();
    expect(take()).toEqual([`metrics a ${METRICS_OP.subscribe} {}`, `metrics a ${METRICS_OP.history} {"range":"24h"}`]);
    made.handle({ type: "metrics", deviceId: "a", sealed: `${METRICS_OP.sample} {"cpu":42}` });
    made.handle({ type: "metrics", deviceId: "a", sealed: `${METRICS_OP.historyData} {"range":"24h","cpu":[1]}` });
    await settled();
    expect(state()["a"]?.latest?.cpu).toBe(42);
    expect(state()["a"]?.history["24h"]?.cpu).toEqual([1]);

    // It restarts: the page keeps its numbers until there are new ones.
    made.handle({ type: "capture_ended", deviceId: "a" });
    made.update([machine("a")], null);
    await settled();
    accept("a", "join 2");
    await settled();
    expect(state()["a"]?.history["24h"]?.cpu).toEqual([1]);
    made.watch(null);
  });

  test("says why there's nothing, and doesn't keep asking", async () => {
    const { made, take, accept, state } = fleet();
    made.connected(true);
    made.watch("1h");
    made.update([machine("stranger"), machine("b"), machine("quiet")], null);
    await settled();
    take();
    made.handle({ type: "view_rejected", deviceId: "b", reason: "the share ended" } as never);
    accept("quiet", "join 2", false);
    await settled();
    expect(state()["stranger"]?.refused).toBe("nobody vouched for it");
    expect(state()["b"]?.refused).toBe("the share ended");
    expect(state()["quiet"]?.refused).toContain("analytics off");
    take();
    made.update([machine("stranger"), machine("b"), machine("quiet")], null);
    await settled();
    expect(take()).toEqual([]);
    // Until something about it changed.
    made.update([machine("b", { permissions: ["health.numbers", "screen.watch"] })], null);
    await settled();
    expect(take()).toContain("start_view b");
    expect(state()["stranger"]).toBeUndefined();
    made.watch(null);
  });

  test("lets go of a machine that's about to be used", async () => {
    const { made, take, accept } = fleet();
    made.connected(true);
    made.watch("1h");
    made.update([machine("a")], null);
    await settled();
    take();
    made.release("a");
    expect(accept("a", "join 1")).toBe(false);
    made.update([machine("a")], "a");
    await settled();
    expect(take()).toEqual([]);
    made.update([machine("a")], null);
    await settled();
    expect(take()).toEqual(["start_view a"]);
    made.watch(null);
  });
});
