// The audit log as the Activity views show it (relay/src/audit.rs): what each
// kind of event is called, which kinds a filter means, and the particulars
// worth a column. Pure, so it's tested on its own.
import { settingsText } from "./fleetSettings.js";
import { summary } from "./permissions.js";

// What the relay recorded beyond who, where and when. Only these fields
// exist; none of them is a secret.
export interface ActivityDetails {
  reason?: string;
  seconds?: number;
  shellUp?: number;
  shellDown?: number;
  filesUp?: number;
  filesDown?: number;
  elevated?: boolean;
  recoveryCode?: boolean;
  factor?: "totp" | "passkey"; // the kind of second factor added, removed or proved
  name?: string;
  startsAt?: number;
  expiresAt?: number;
  singleView?: boolean;
  permissions?: string; // what a share gives, comma-separated
  settings?: string; // what a fleet says of its machines' settings
  value?: string; // what the setting called `name` is now
  newAddress?: boolean; // a sign-in from a network the account hadn't used
  newBrowser?: boolean;
  trustedDevice?: boolean; // a trusted browser stood in for the second factor
  terminal?: boolean; // done with one of the relay's own commands
}

export interface ActivityEvent {
  id: number;
  at: number; // unix seconds
  kind: string;
  userId: number | null; // who did it; null for an unknown account
  userEmail: string | null;
  subjectId: number | null; // the account it was done to, if another
  subjectEmail: string | null;
  machineId: string | null;
  machineName: string | null;
  through: string | null; // "owner", "share", or the groups it was by
  ip: string | null;
  userAgent: string | null;
  details: ActivityDetails;
}

export interface ActivityPage {
  events: ActivityEvent[]; // newest first
  next: number | null; // pass as `before` for the next page
  sees?: { actions: boolean; machines: boolean }; // of everyone's: what's in it (relay/src/sight.rs)
}

export interface ActivityFilter {
  machine?: string;
  user?: number;
  category?: Category;
  since?: number;
  until?: number;
  before?: number;
  limit?: number;
}

export type Category = "all" | "sessions" | "actions" | "account" | "machines";

export const CATEGORIES: readonly (readonly [Category, string])[] = [
  ["all", "Everything"],
  ["sessions", "Views"],
  ["actions", "Actions"],
  ["account", "Account"],
  ["machines", "Machines & access"],
];

const LABELS: Record<string, [Exclude<Category, "all">, string]> = {
  sign_in: ["account", "Signed in"],
  sign_in_failed: ["account", "Sign-in failed"],
  mfa_failed: ["account", "Wrong second factor"],
  step_up: ["account", "Confirmed identity"],
  signed_up: ["account", "Account created"],
  join_asked: ["account", "Asked to join"],
  join_approved: ["account", "Let in"],
  join_refused: ["account", "Refused to let in"],
  password_changed: ["account", "Password changed"],
  mfa_added: ["account", "Second factor added"],
  mfa_removed: ["account", "Second factor removed"],
  recovery_codes_regenerated: ["account", "New recovery codes"],
  mfa_reset: ["account", "Two-factor reset by the admin"],
  user_disabled: ["account", "Account disabled"],
  user_enabled: ["account", "Account enabled"],
  invite_created: ["account", "Invite created"],
  invite_revoked: ["account", "Invite revoked"],
  account_limits_changed: ["account", "Limits of an account changed"],
  relay_setting_changed: ["account", "Relay setting changed"],
  relay_group_created: ["account", "Relay group made"],
  relay_group_changed: ["account", "Relay group changed"],
  relay_group_removed: ["account", "Relay group removed"],
  relay_group_joined: ["account", "Put in a relay group"],
  relay_group_left: ["account", "Taken out of a relay group"],
  backup_taken: ["account", "Backup taken"],
  alert_way_added: ["account", "Way to be alerted added"],
  alert_way_removed: ["account", "Way to be alerted removed"],
  address_refused: ["account", "Address refused"],
  networks_changed: ["account", "Allowed networks changed"],
  sign_in_alerts_changed: ["account", "Sign-in alerts changed"],
  device_trusted: ["account", "Browser trusted"],
  device_forgotten: ["account", "Trusted browser forgotten"],
  machine_enrolled: ["machines", "Machine enrolled"],
  machine_renamed: ["machines", "Machine renamed"],
  machine_removed: ["machines", "Machine removed"],
  machine_moved: ["machines", "Machine moved"],
  enrollment_key_made: ["machines", "Setup file for many machines made"],
  enrollment_key_stopped: ["machines", "Setup file for many machines stopped"],
  fleet_created: ["machines", "Fleet created"],
  fleet_renamed: ["machines", "Fleet renamed"],
  fleet_settings_changed: ["machines", "Fleet settings changed"],
  own_permissions_changed: ["machines", "Permissions from above changed"],
  fleet_offered: ["machines", "Fleet offered"],
  offer_ended: ["machines", "Fleet's offer ended"],
  fleet_taken_over: ["machines", "Fleet taken over"],
  fleet_removed: ["machines", "Fleet removed"],
  group_created: ["machines", "Group created"],
  group_changed: ["machines", "Group changed"],
  group_removed: ["machines", "Group removed"],
  group_joined: ["machines", "Put in a group"],
  group_left: ["machines", "Taken out of a group"],
  change_proposed: ["machines", "Large change proposed"],
  change_agreed: ["machines", "Large change agreed to"],
  proposal_dropped: ["machines", "Large change dropped"],
  second_person_changed: ["machines", "Rule for large changes changed"],
  share_granted: ["machines", "Shared"],
  share_revoked: ["machines", "Share revoked"],
  view_started: ["sessions", "View started"],
  view_ended: ["sessions", "View ended"],
  view_rejected: ["sessions", "Refused by the machine"],
  view_elevated: ["sessions", "Took control"],
  shell_used: ["actions", "Used a shell"],
  script_left: ["actions", "Left a script for when it's back"],
  files_used: ["actions", "Used files"],
  clipboard_image_pasted: ["actions", "Pasted a picture"],
  power: ["actions", "Power action"],
  ctrl_alt_del: ["actions", "Ctrl+Alt+Del"],
  end_process: ["actions", "Ended a process"],
  config_changed: ["actions", "Changed the config"],
  update_install: ["actions", "Installed an update"],
};

// "View started"; an unknown kind (a newer relay) as it's spelled.
export function eventLabel(kind: string): string {
  return LABELS[kind]?.[1] ?? kind.replaceAll("_", " ");
}

export function eventCategory(kind: string): Category {
  return LABELS[kind]?.[0] ?? "all";
}

// The kinds a category asks the relay for; empty for everything.
export function kindsFor(category: Category): string[] {
  if (category === "all") return [];
  return Object.entries(LABELS)
    .filter(([, [of]]) => of === category)
    .map(([kind]) => kind);
}

// The query string for /api/audit: only what's set.
export function activityQuery(filter: ActivityFilter): string {
  const params = new URLSearchParams();
  if (filter.machine !== undefined) params.set("machine", filter.machine);
  if (filter.user !== undefined) params.set("user", String(filter.user));
  const kinds = kindsFor(filter.category ?? "all");
  if (kinds.length > 0) params.set("kind", kinds.join(","));
  if (filter.since !== undefined) params.set("since", String(Math.floor(filter.since)));
  if (filter.until !== undefined) params.set("until", String(Math.floor(filter.until)));
  if (filter.before !== undefined) params.set("before", String(filter.before));
  if (filter.limit !== undefined) params.set("limit", String(filter.limit));
  const query = params.toString();
  return query === "" ? "" : `?${query}`;
}

// "1.2 MB", "340 B".
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
}

// "1h 04m", "3m 12s", "8s".
export function formatDuration(seconds: number): string {
  const total = Math.max(0, Math.round(seconds));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const rest = total % 60;
  if (hours > 0) return `${hours}h ${String(minutes).padStart(2, "0")}m`;
  if (minutes > 0) return `${minutes}m ${String(rest).padStart(2, "0")}s`;
  return `${rest}s`;
}

// Who did it, or null for an account that doesn't exist.
export function eventActor(event: ActivityEvent): string | null {
  return event.userEmail ?? (event.details.terminal === true ? "the relay's terminal" : null);
}

// Of these, the name is the new one, or where it went.
const TO = ["machine_renamed", "machine_moved", "fleet_renamed"];

// The particulars of an event in a few words, for its Details column.
export function describeDetails(event: ActivityEvent): string {
  const { details } = event;
  const parts: string[] = [];
  if (event.subjectEmail !== null && event.subjectId !== event.userId) parts.push(event.subjectEmail);
  if (event.through !== null && event.kind !== "view_ended") parts.push(describeThrough(event.through));
  if (details.reason !== undefined) parts.push(details.reason);
  if (details.factor !== undefined) parts.push(describeFactor(event.kind, details.factor));
  if (details.name !== undefined) parts.push(`${TO.includes(event.kind) ? "to " : ""}"${details.name}"`);
  if (details.seconds !== undefined) parts.push(formatDuration(details.seconds));
  const traffic: [number | undefined, string][] = [
    [details.shellUp, "shell ↑"],
    [details.shellDown, "shell ↓"],
    [details.filesUp, "files ↑"],
    [details.filesDown, "files ↓"],
  ];
  for (const [bytes, label] of traffic) if (bytes !== undefined) parts.push(`${label} ${formatBytes(bytes)}`);
  if (details.elevated === false) parts.push("not elevated");
  if (details.recoveryCode === true) parts.push("with a recovery code");
  if (details.trustedDevice === true) parts.push("on a trusted browser");
  if (details.newAddress === true || details.newBrowser === true) parts.push(`from ${newInSignIn(details)}`);
  if (details.permissions !== undefined) {
    const permissions = details.permissions.split(",");
    parts.push(event.kind.startsWith("relay_") ? onRelay(permissions) : summary(permissions));
  }
  if (details.settings !== undefined) parts.push(settingsText(details.settings));
  if (details.singleView === true) parts.push("one visit");
  if (details.value !== undefined) parts.push(event.kind === "enrollment_key_made" ? `up to ${details.value} machines` : details.value);
  return parts.join(" · ");
}

// What a relay group may do; its own page has them by name.
const onRelay = (permissions: string[]): string =>
  permissions.includes("*") ? "everything" : `${permissions.length} ${permissions.length === 1 ? "permission" : "permissions"}`;

const describeThrough = (through: string): string =>
  through === "owner" ? "as the owner" : through === "share" ? "by a share" : `by ${through}`;

// "a new address and browser": what about a sign-in the account hadn't seen.
export function newInSignIn({ newAddress, newBrowser }: { newAddress?: boolean; newBrowser?: boolean }): string {
  if (newAddress === true && newBrowser === true) return "a new address and browser";
  return newAddress === true ? "a new address" : "a new browser";
}

// "passkey" for one added or removed, "with a passkey" for one proved.
function describeFactor(kind: string, factor: "totp" | "passkey"): string {
  const changed = kind === "mfa_added" || kind === "mfa_removed";
  if (factor === "passkey") return changed ? "passkey" : "with a passkey";
  return changed ? "authenticator app" : "with a code";
}
