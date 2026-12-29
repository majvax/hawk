// Every machine's numbers at once, for the overview. Each online machine
// whose analytics this account may read gets a view of its own that's only
// for them ("numbers" in start_view): the machine captures nothing and the
// relay sees none of it. Only while a page asks for them, and not for the
// machine being used, whose own view has them already.
import { may } from "../permissions.js";
import type { DashboardCommand, DashboardEvent, Machine } from "../protocol.js";
import type { ChannelMessage } from "../security/e2e.js";
import { EMPTY_METRICS, MetricsManager, type MetricsRange, type MetricsState, type Sample } from "./metrics.js";

export interface FleetEntry extends MetricsState {
  // Why there are no numbers from a machine that should have some.
  refused: string | null;
}

export type FleetState = Readonly<Record<string, FleetEntry>>;

// What the fleet needs of a ViewSession.
export interface NumbersSession {
  readonly join: { statement: string; signature: string };
  isAnsweredBy(statement: string): boolean;
  accept(answer: { statement: string; signature: string; wrappedKey: string }): Promise<void>;
  sealMetrics(op: number, header: object): Promise<string> | null;
  openMetrics(sealed: string): Promise<ChannelMessage | null>;
  abandon(): void;
}

export interface FleetOptions {
  // Checks the machine's key and starts a session with it, or says why not.
  start: (machine: Machine) => Promise<NumbersSession | { refused: string }>;
  send: (command: DashboardCommand) => boolean;
  // Changes when a refused machine is worth asking again.
  admission: (machine: Machine) => string;
  onChange: (state: FleetState) => void;
  onSample: (machineId: string, sample: Sample) => void;
}

interface Link {
  session: NumbersSession | null;
  manager: MetricsManager;
  // What's sent and what came, each in order.
  sending: Promise<void>;
  receiving: Promise<void>;
}

// Old enough that the charts would look stopped.
const REFRESH_MS: Record<MetricsRange, number> = {
  "5m": 60_000,
  "1h": 30_000,
  "24h": 120_000,
  "7d": 900_000,
  "30d": 900_000,
  "90d": 900_000,
};

export class Fleet {
  private readonly links = new Map<string, Link>();
  private readonly refusals = new Map<string, { admission: string; reason: string }>();
  private machines: Machine[] = [];
  private inUse: string | null = null;
  // The range on the page, or null while no page shows the fleet.
  private range: MetricsRange | null = null;
  // Whether the relay knows views for numbers: one that doesn't would have
  // every machine capture its screen.
  private able = false;
  private state: Record<string, FleetEntry> = {};
  private timer: ReturnType<typeof setInterval> | null = null;

  constructor(private readonly options: FleetOptions) {}

  watch(range: MetricsRange | null): void {
    this.range = range;
    if (this.timer !== null) clearInterval(this.timer);
    this.timer = null;
    if (range !== null) {
      for (const link of this.links.values()) link.manager.requestHistory(range);
      this.timer = setInterval(() => {
        for (const link of this.links.values()) link.manager.requestHistory(range);
      }, REFRESH_MS[range]);
    }
    this.settle();
  }

  // A new connection to the relay: every view on the old one is gone.
  connected(able: boolean): void {
    this.able = able;
    for (const id of [...this.links.keys()]) this.drop(id, false);
    this.settle();
  }

  update(machines: Machine[], inUse: string | null): void {
    this.machines = machines;
    this.inUse = inUse;
    for (const id of Object.keys(this.state)) {
      if (!machines.some((machine) => machine.id === id)) {
        delete this.state[id];
        this.publish();
      }
    }
    this.settle();
  }

  // Lets go of a machine that's about to be used. The relay turns its view
  // into the real one, so there's nothing to stop.
  release(id: string): void {
    this.inUse = id;
    this.drop(id, false);
  }

  // Whether the event was about one of these views.
  handle(event: DashboardEvent): boolean {
    if (!("deviceId" in event)) return false;
    const id = event.deviceId;
    const link = this.links.get(id);
    if (link === undefined || id === this.inUse) return false;
    const { session } = link;
    switch (event.type) {
      case "view_accepted":
        if (session?.isAnsweredBy(event.statement) !== true) return true;
        session.accept(event).then(
          () => {
            if (this.links.get(id) !== link) return;
            if (event.analytics !== true) {
              this.drop(id, true);
              this.refuse(id, "Its settings keep analytics off.");
              return;
            }
            link.manager.attach(this.sender(id, link, session));
            if (this.range !== null) link.manager.requestHistory(this.range);
          },
          (error: unknown) => {
            if (this.links.get(id) !== link) return;
            this.drop(id, true);
            this.refuse(id, error instanceof Error ? error.message : String(error));
          },
        );
        return true;
      case "metrics":
        if (session === null) return true;
        link.receiving = link.receiving
          .then(() => session.openMetrics(event.sealed))
          .then((opened) => {
            if (opened !== null && this.links.get(id) === link) link.manager.handle(opened.op, opened.header, opened.data);
          })
          .catch((error: unknown) => console.error("metrics message:", error));
        return true;
      case "view_rejected":
        this.drop(id, false);
        this.refuse(id, event.reason);
        return true;
      case "capture_ended":
        // It went away; its machine_updated says when it's back.
        this.drop(id, false);
        return true;
      default:
        return true;
    }
  }

  // Opens the views that are missing and stops those nobody needs.
  private settle(): void {
    const wanted = new Set<string>();
    if (this.range !== null && this.able) {
      for (const machine of this.machines) {
        // Looking at the numbers would use up a share that's for one view.
        if (!machine.online || !may(machine, "health.numbers") || machine.singleView) continue;
        if (machine.id === this.inUse) continue;
        const refusal = this.refusals.get(machine.id);
        if (refusal !== undefined) {
          if (refusal.admission === this.options.admission(machine)) continue;
          this.refusals.delete(machine.id);
        }
        wanted.add(machine.id);
        if (!this.links.has(machine.id)) this.open(machine);
      }
    }
    for (const id of [...this.links.keys()]) if (!wanted.has(id)) this.drop(id, true);
  }

  private open(machine: Machine): void {
    const { id } = machine;
    const link: Link = {
      session: null,
      manager: new MetricsManager(
        (metrics) => {
          if (this.links.get(id) !== link) return;
          // What was there stays on the page until there's something newer.
          const before = this.state[id];
          this.state[id] = {
            ...metrics,
            info: metrics.info ?? before?.info ?? null,
            history: { ...before?.history, ...metrics.history },
            refused: null,
          };
          this.publish();
        },
        (sample) => this.options.onSample(id, sample),
      ),
      sending: Promise.resolve(),
      receiving: Promise.resolve(),
    };
    link.manager.watch(true);
    this.links.set(id, link);
    void this.options.start(machine).then(
      (session) => {
        if (this.links.get(id) !== link) return;
        if ("refused" in session) {
          this.drop(id, false);
          this.refuse(id, session.refused);
          return;
        }
        link.session = session;
        if (!this.options.send({ type: "start_view", deviceId: id, join: session.join, numbers: true })) {
          this.drop(id, false);
        }
      },
      (error: unknown) => {
        if (this.links.get(id) !== link) return;
        this.drop(id, false);
        this.refuse(id, error instanceof Error ? error.message : String(error));
      },
    );
  }

  private sender(id: string, link: Link, session: NumbersSession) {
    return (op: number, header: object): boolean => {
      const sealed = session.sealMetrics(op, header);
      if (sealed === null || this.links.get(id) !== link) return false;
      link.sending = link.sending
        .then(() => sealed)
        .then((payload) => {
          if (this.links.get(id) === link) this.options.send({ type: "metrics", deviceId: id, sealed: payload });
        })
        .catch((error: unknown) => console.error("sealing metrics request:", error));
      return true;
    };
  }

  private drop(id: string, tell: boolean): void {
    const link = this.links.get(id);
    if (link === undefined) return;
    this.links.delete(id);
    link.manager.close();
    link.session?.abandon();
    if (tell && link.session !== null) this.options.send({ type: "stop_view", deviceId: id });
  }

  private refuse(id: string, reason: string): void {
    const machine = this.machines.find((candidate) => candidate.id === id);
    if (machine !== undefined) this.refusals.set(id, { admission: this.options.admission(machine), reason });
    this.state[id] = { ...EMPTY_METRICS, refused: reason };
    this.publish();
  }

  private publish(): void {
    this.options.onChange({ ...this.state });
  }
}
