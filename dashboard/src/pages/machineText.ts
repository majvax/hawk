// What the pages say of a machine, in a word or two.
import { describeLimits, formatAgo } from "../api.js";
import { formatDuration } from "../analytics/metrics.js";
import { summary } from "../permissions.js";
import { type Machine, hasFeature } from "../protocol.js";

// What this account has on a machine, in a word or two.
export function accessName(machine: Machine): string {
  if (machine.owner) return "Owner";
  if (machine.fleet === null) return "Not added yet";
  return summary(machine.permissions, (feature) => hasFeature(machine, feature));
}

export function formatBitrate(kbps: number): string {
  return kbps >= 1000 ? `${(kbps / 1000).toFixed(1)} Mb/s` : `${kbps} kb/s`;
}

// "up 2h 14m" while online, "seen 4m ago" otherwise.
export function presence(machine: Machine, now: number): string {
  if (machine.online) {
    if (machine.connectedAt === null) return "Online";
    return `up ${formatDuration((now - Date.parse(machine.connectedAt)) / 1000)}`;
  }
  return machine.lastSeenAt === null ? "Never connected" : `seen ${formatAgo(machine.lastSeenAt, now)}`;
}

// The time limits on a share this user was given, if any.
export function accessTerms(machine: Machine): string {
  if (machine.owner) return "";
  return describeLimits({ from: null, until: machine.accessExpiresAt, once: machine.singleView });
}

// Online, offline, or on its way back from a restart it announced.
export function statusText(machine: Machine): string {
  if (machine.restarting === true) return machine.online ? "Restarting…" : "Restarting";
  return machine.online ? "Online" : "Offline";
}

export function statusTone(machine: Machine): "ok" | "warn" | "idle" {
  if (machine.restarting === true) return "warn";
  return machine.online ? "ok" : "idle";
}
