import { useCallback, useEffect, useRef, useState } from "react";

import type { DashboardEvent } from "../protocol.js";
import { socketProtocols, socketUrl } from "../relay.js";
import { ViewSession, trustMachine } from "../security/e2e.js";
import type { Identity } from "../security/keys.js";
import { useStepUp } from "../security/stepUp.js";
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
}

// For as long as the dashboard is open: a script goes on with its page away.
export function useScripts(identity: Identity): Scripts {
  const [state, setState] = useState<RunnerState>(NOTHING_SENT);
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

  const made = useRef<ScriptRunner | null>(null);
  const runner = (made.current ??= new ScriptRunner({
    connect,
    start: async (machine) => {
      const trust = await trustMachine(identity, machine);
      if (!trust.ok) return { refused: NOT_TRUSTED[trust.reason] ?? trust.reason };
      return ViewSession.start(identity, machine.id, trust.machineKey);
    },
    stepUp: () => stepUp.current(),
    onChange,
  }));

  useEffect(
    () => () => {
      runner.close();
      if (timer.current !== null) window.clearTimeout(timer.current);
    },
    [runner],
  );

  return { state, runner };
}
