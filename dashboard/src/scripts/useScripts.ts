import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import type { DashboardEvent, Machine } from "../protocol.js";
import { socketProtocols, socketUrl } from "../relay.js";
import { ViewSession, trustMachine } from "../security/e2e.js";
import type { Identity } from "../security/keys.js";
import { useStepUp } from "../security/stepUp.js";
import { Copies } from "./copies.js";
import { WaitingScripts } from "./waiting.js";
import { type Connection, NOTHING_SENT, type RunnerState, ScriptRunner } from "./runner.js";

const NOT_TRUSTED: Record<string, string> = {
  "re-enroll": "This machine has to be enrolled again.",
  unendorsed: "Its owner hasn't vouched for this machine's key yet.",
  "owner-key-changed": "Its owner's key isn't the one this browser knows. Open the machine to see more.",
  "bad-endorsement": "This machine's key isn't the one its owner vouched for.",
};

function connect(onEvent: (event: DashboardEvent) => void, onClose: () => void): Connection {
  const socket = new WebSocket(socketUrl("/v1/dashboard"), socketProtocols());
  socket.binaryType = "arraybuffer";
  socket.addEventListener("message", ({ data }: MessageEvent) => {
    if (typeof data === "string") onEvent(JSON.parse(data) as DashboardEvent);
  });
  socket.addEventListener("close", onClose);
  return {
    send: (command) => {
      if (socket.readyState !== WebSocket.OPEN) return false;
      socket.send(JSON.stringify(command));
      return true;
    },
    close: () => {
      socket.removeEventListener("close", onClose);
      socket.close();
    },
  };
}

export interface Scripts {
  state: RunnerState;
  runner: ScriptRunner;
  // Has what the relay kept for these machines among what was sent.
  loadCopies: (machines: readonly Machine[]) => Promise<void>;
  removeCopies: (id: string) => Promise<void>;
  // The same for what still waits there, and `takes`: the kinds of script
  // each machine can be left while it's off.
  loadWaiting: (machines: readonly Machine[]) => Promise<void>;
  takes: ReadonlyMap<string, string[]>;
}

// For as long as the dashboard is open: a script goes on with its page away.
// `storeKey` is what the account's own things on the relay are sealed with,
// once this browser has it.
export function useScripts(identity: Identity, storeKey: () => CryptoKey | undefined): Scripts {
  const [state, setState] = useState<RunnerState>(NOTHING_SENT);
  const [takes, setTakes] = useState<ReadonlyMap<string, string[]>>(new Map());
  const latest = useRef<RunnerState>(NOTHING_SENT);
  const timer = useRef<number | null>(null);
  const requestStepUp = useStepUp();
  const stepUp = useRef(requestStepUp);
  stepUp.current = requestStepUp;

  // A few times a second at most, however many machines are talking.
  const onChange = useCallback((next: RunnerState): void => {
    latest.current = next;
    timer.current ??= window.setTimeout(() => {
      timer.current = null;
      setState(latest.current);
    }, 100);
  }, []);

  const kept = useRef<Copies | null>(null);
  const copies = (kept.current ??= new Copies(storeKey));
  const left = useRef<WaitingScripts | null>(null);
  const waiting = (left.current ??= new WaitingScripts(identity, storeKey));
  const made = useRef<ScriptRunner | null>(null);
  const runner = (made.current ??= new ScriptRunner({
    connect,
    start: async (machine) => {
      const trust = await trustMachine(identity, machine);
      if (!trust.ok) return { refused: NOT_TRUSTED[trust.reason] ?? trust.reason };
      return ViewSession.start(identity, machine.id, trust.machineKey);
    },
    stepUp: () => stepUp.current(),
    hand: (machineId) => copies.hand(machineId),
    leave: (machineId, id, script, until) => waiting.leave(machineId, id, script, until),
    takeBack: (machineId, id) => waiting.remove(machineId, id),
    onChange,
  }));

  useEffect(
    () => () => {
      runner.close();
      if (timer.current !== null) window.clearTimeout(timer.current);
    },
    [runner],
  );

  const actions = useMemo(
    () => ({
      loadCopies: async (machines: readonly Machine[]): Promise<void> => runner.showCopies(await copies.load(), machines),
      removeCopies: async (id: string): Promise<void> => {
        await copies.remove(id);
        runner.forgetCopies(id);
      },
      loadWaiting: async (machines: readonly Machine[]): Promise<void> => {
        const before = runner.left();
        const loaded = await waiting.load(machines);
        if (loaded === null) return;
        setTakes(loaded.kinds);
        runner.showWaiting(loaded.waiting, machines, before);
      },
    }),
    [runner, copies, waiting],
  );
  return { state, runner, takes, ...actions };
}
