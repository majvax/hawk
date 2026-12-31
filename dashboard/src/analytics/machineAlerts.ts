// Alerts with no dashboard open. A machine checks its own numbers against
// its owner's rules (agent/linux/src/alerts.rs, whose shapes these are) and asks the
// relay to tell them, by the ways set in Settings. The relay itself says when
// a machine is offline (relay/src/machine_alerts.rs). Pure, so it's tested on
// its own; what the open dashboard checks by itself is alerts.ts.

export type RuleKind = "cpu" | "memory" | "disk" | "temperature";

export interface MachineRule {
  enabled: boolean;
  limit: number; // percent in use, percent free for a disk, or °C
  seconds: number;
  tell: string[]; // ids of ways
}

export interface MachineRules extends Record<RuleKind, MachineRule> {
  discreet: string[]; // the ways that aren't told what happened
  over: boolean; // whether to say when it's back to normal
}

export interface AlertEntry {
  t: number; // unix milliseconds
  kind: RuleKind;
  fired: boolean; // or it's over
  message: string;
}

export interface MachineAlerts {
  rules: MachineRules;
  log: AlertEntry[]; // newest first
  active: RuleKind[];
}

export interface OfflineRule {
  enabled: boolean;
  seconds: number;
  tell: string[];
  over: boolean;
}

export type WayKind = "email" | "webhook" | "discord" | "slack" | "ntfy" | "sms" | "app";

export interface AlertWay {
  id: string;
  kind: WayKind;
  name: string;
  host: string | null; // or a number's last digits: the rest stays on the relay
  confirmed?: boolean; // false for a number whose code hasn't been typed in
  lastAt: number | null; // unix seconds
  lastError: string | null;
}

export interface AlertWays {
  ways: AlertWay[];
  email: boolean; // whether the relay can send this account email
  sms?: boolean; // whether it sends text messages
  private: boolean; // whether it calls addresses in its own network
}

export interface RuleField {
  kind: RuleKind;
  label: string;
  unit: string;
  min: number;
  max: number;
  timed: boolean; // a disk doesn't fill for a moment
}

export const RULE_FIELDS: readonly RuleField[] = [
  { kind: "cpu", label: "CPU over", unit: "%", min: 1, max: 100, timed: true },
  { kind: "memory", label: "Memory over", unit: "%", min: 1, max: 100, timed: true },
  { kind: "disk", label: "A drive's free space under", unit: "%", min: 1, max: 99, timed: false },
  { kind: "temperature", label: "Temperature over", unit: "°C", min: 20, max: 130, timed: true },
];

export const WAY_KINDS: readonly { kind: WayKind; label: string; hint: string; example: string }[] = [
  { kind: "email", label: "Email", hint: "To this account's own address.", example: "" },
  {
    kind: "ntfy",
    label: "ntfy",
    hint: "The address of a topic. Anyone who knows it can read it, so choose a name nobody would guess.",
    example: "https://ntfy.sh/your-topic",
  },
  {
    kind: "sms",
    label: "Text message",
    hint: "Your number, with its country. It gets a code to type in here.",
    example: "+33 6 12 34 56 78",
  },
  {
    kind: "discord",
    label: "Discord",
    hint: "In Discord: the channel's settings, Integrations, Webhooks, Copy webhook URL.",
    example: "https://discord.com/api/webhooks/…",
  },
  {
    kind: "slack",
    label: "Slack",
    hint: "The address of an incoming webhook, from your Slack app's settings.",
    example: "https://hooks.slack.com/services/…",
  },
  {
    kind: "webhook",
    label: "Webhook",
    hint: "Called with a POST and JSON: event, machine, message, details, at.",
    example: "https://example.com/hook",
  },
];

// The ones that can be told: a number that isn't confirmed can't.
export const usableWays = (ways: AlertWay[]): AlertWay[] => ways.filter((way) => way.confirmed !== false);

// What this relay can do for this account.
export const offered = (kind: WayKind, view: AlertWays | null): boolean =>
  kind === "email" ? view?.email === true : kind === "sms" ? view?.sms === true : true;

// A phone adds itself, so it isn't one to choose.
export const wayLabel = (kind: WayKind): string => kind === "app" ? "Phone app" : WAY_KINDS.find((way) => way.kind === kind)?.label ?? kind;

export const toggled = (list: readonly string[], id: string, on: boolean): string[] =>
  on ? [...list.filter((other) => other !== id), id] : list.filter((other) => other !== id);

// The rules without ways that have since been removed: the machine refuses
// more than a few, and can't know which still exist.
export function withKnownWays(rules: MachineRules, ways: readonly AlertWay[]): MachineRules {
  const known = (ids: string[]): string[] => ids.filter((id) => ways.some((way) => way.id === id));
  const rule = (kind: RuleKind): MachineRule => ({ ...rules[kind], tell: known(rules[kind].tell) });
  return {
    cpu: rule("cpu"),
    memory: rule("memory"),
    disk: rule("disk"),
    temperature: rule("temperature"),
    discreet: known(rules.discreet),
    over: rules.over,
  };
}

// Rules that are on and tell nobody: they'd only be written in the log.
export const silentRules = (rules: MachineRules): RuleField[] =>
  RULE_FIELDS.filter(({ kind }) => rules[kind].enabled && rules[kind].tell.length === 0);

// "offline for 5 min · CPU over 90%": what its owner is told of. For the owner,
// a rule that tells nobody doesn't count.
export function rulesText(offline: OfflineRule | null, rules: MachineRules | null, owner: boolean): string {
  const tells = ({ enabled, tell }: { enabled: boolean; tell: string[] }): boolean => enabled && (!owner || tell.length > 0);
  return [
    ...(offline !== null && tells(offline) ? [`Offline for ${Math.round(offline.seconds / 60)} min`] : []),
    ...(rules === null ? [] : RULE_FIELDS.filter(({ kind }) => tells(rules[kind])).map(({ kind, label, unit }) =>
      `${label} ${rules[kind].limit}${unit === "%" ? "%" : ` ${unit}`}`)),
  ].join(" · ");
}
