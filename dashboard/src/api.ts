// Typed wrappers over the relay's /api routes (relay/src/api.rs). Served by
// the relay, the session lives in an HttpOnly cookie and nothing here
// touches it; a standalone dashboard keeps a bearer token instead (relay.ts).
// Nothing here sees a password either: keys.ts derives what's sent from it.

import type { Joining, Waits } from "./joining.js";
import { type ActivityFilter, type ActivityPage, activityQuery } from "./activity.js";
import type { Company } from "./company.js";
import type { AlertWays, OfflineRule, WayKind } from "./analytics/machineAlerts.js";
import { type Said, stricter } from "./recommended.js";
import type { RelayPermission } from "./relayGroups.js";
import type { RelaySetting, RelaySettings } from "./relaySettings.js";
import { apiUrl, relayPageUrl, sessionToken, setSessionToken } from "./relay.js";
import type { CreationOptionsJson, RequestOptionsJson } from "./security/webauthn.js";

export interface User {
  id: number;
  email: string;
  relay: string[]; // what it may do on the relay itself; "*" for everything
  mfa: boolean; // has a second factor
  emailVerified: boolean; // always true on a relay that doesn't send email
  // The admin requires a second factor and this account has none: setting
  // one up is all the relay allows until it does.
  mfaSetupRequired: boolean;
  passkeys: boolean; // one of the second factors is a passkey
  // Where this relay's passkeys work (a domain); null when it has them off.
  passkeyRpId: string | null;
}

export interface AdminUserRow {
  id: number;
  email: string;
  operator: boolean; // has some say on the relay itself
  above: boolean; // more than you have: only they can do something to it
  disabled: boolean;
  createdAt: number; // unix seconds
  mfa: boolean;
  emailVerified: boolean;
  limits: boolean; // some of its own
  networks: boolean; // limits where it can be used from
}

export interface InviteInfo {
  grantsAdmin: boolean;
  expiresAt: number;
  email: string | null; // the only address it works for
}

export interface PendingInvite {
  id: number;
  createdAt: number;
  expiresAt: number;
}

export interface CreatedInvite extends PendingInvite {
  token: string; // shown once; the server keeps only its hash
}

export class ApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
    // The action needs a second factor proved in the last few minutes.
    readonly stepUp = false,
  ) {
    super(message);
  }
}

// Asks the user for a second factor and steps the session up; resolves false when
// they cancel. Set by the signed-in console (see StepUpProvider).
let stepUpHandler: (() => Promise<boolean>) | null = null;

export function setStepUpHandler(handler: (() => Promise<boolean>) | null): void {
  stepUpHandler = handler;
}

async function send<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = {};
  if (body !== undefined) headers["content-type"] = "application/json";
  const token = sessionToken();
  if (token !== null) headers.authorization = `Bearer ${token}`;
  const response = await fetch(apiUrl(path), {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  // A sign-in from a standalone dashboard: the session to keep.
  const issued = response.headers.get("x-hawk-session");
  if (issued !== null) setSessionToken(issued);
  if (response.status === 401 && token !== null) setSessionToken(null);
  if (!response.ok) {
    let message = `request failed (${response.status})`;
    let stepUp = false;
    try {
      const payload = (await response.json()) as { error?: string; stepUp?: boolean };
      if (payload.error !== undefined) message = payload.error;
      stepUp = payload.stepUp === true;
    } catch {
      // not JSON; keep the generic message
    }
    throw new ApiError(response.status, message, stepUp);
  }
  return response.status === 204 ? (undefined as T) : ((await response.json()) as T);
}

// A request that, when the relay wants a fresh second factor first, asks
// for one and tries once more; unless told not to `ask`.
async function request<T>(method: string, path: string, body?: unknown, ask = true): Promise<T> {
  try {
    return await send<T>(method, path, body);
  } catch (error) {
    if (!(error instanceof ApiError && error.stepUp) || stepUpHandler === null || !ask) throw error;
    if (!(await stepUpHandler())) throw new ApiError(error.status, "cancelled: this needs your passkey or a code");
    return send<T>(method, path, body);
  }
}

// Resolves to null when not logged in.
export async function getSession(): Promise<User | null> {
  try {
    return await request<User>("GET", "/api/session");
  } catch (error) {
    if (error instanceof ApiError && error.status === 401) return null;
    throw error;
  }
}

// How to derive this account's keys from its password. "legacy" accounts
// still log in with the password itself until they're upgraded.
export interface LoginParams {
  kdf: "pbkdf2-sha256" | "legacy";
  iterations: number;
}

// An identity key as stored on the relay: the public half, and the private
// half encrypted under the password (base64).
export interface KeyUpload {
  publicKey: string;
  wrappedKey: string;
  iterations: number;
}

export const loginParams = (email: string) => request<LoginParams>("POST", "/api/login/params", { email });
// A correct password on an account with a second factor gets a ticket to
// trade for a session with a code or a passkey, rather than a session.
// passkeyRpId is set when the account has a passkey to answer with,
// rememberDays when this browser can be trusted to skip this next time.
export type LoginResult =
  | User
  | { mfaRequired: true; ticket: string; passkeyRpId: string | null; rememberDays?: number | null };
// `password` is the derived auth key, or for a legacy account the password.
export const login = (email: string, password: string) =>
  request<LoginResult>("POST", "/api/login", { email, password });
// A second factor as sent: a code (from an authenticator app, or a recovery
// code), or a passkey's answer (webauthn.ts) to the challenge the relay gave.
export type FactorAnswer = { code: string } | { passkey: unknown };
export const loginMfa = (ticket: string, answer: FactorAnswer, remember: boolean) =>
  request<User>("POST", "/api/login/mfa", { ticket, ...answer, remember });
export const loginPasskeyChallenge = (ticket: string) =>
  send<RequestOptionsJson>("POST", "/api/login/mfa/passkey", { ticket });
export const logout = () => request<void>("POST", "/api/logout").finally(() => setSessionToken(null));
export const getInvite = (token: string) => request<InviteInfo>("GET", `/api/invites/${encodeURIComponent(token)}`);
export const getJoining = () => request<Joining>("GET", "/api/joining");
// `token` is an invite's; null where people can join without one, with a note
// for whoever approves it.
export const signup = (token: string | null, email: string, password: string, key: KeyUpload, note: string) =>
  request<User | { waits: Waits }>("POST", "/api/signup", { token, email, password, note, ...key });
export const getAccountKey = () => request<{ publicKey: string; wrappedKey: string }>("GET", "/api/account/key");
export const upgradeAccount = (currentPassword: string, password: string, key: KeyUpload) =>
  request<void>("POST", "/api/account/upgrade", { currentPassword, password, ...key });
export const lookupUserKey = (email: string) =>
  request<{ userId: number; email: string; publicKey: string | null }>("POST", "/api/users/lookup", { email });

export interface Session {
  id: number;
  userAgent: string | null; // null for sessions from before this was recorded
  ip: string | null;
  createdAt: number;
  expiresAt: number;
  current: boolean; // the session this dashboard is using
}

// Both passwords as derived auth keys, and the identity key re-wrapped
// under the new one.
export const changePassword = (currentPassword: string, newPassword: string, wrappedKey: string) =>
  request<void>("POST", "/api/account/password", { currentPassword, newPassword, wrappedKey });
export const listSessions = () => request<Session[]>("GET", "/api/sessions");

// Proves a second factor for this session for the next few minutes.
export const stepUp = (answer: FactorAnswer) => send<{ until: number }>("POST", "/api/account/step-up", answer);
export const stepUpPasskeyChallenge = () => send<RequestOptionsJson>("POST", "/api/account/step-up/passkey");
export const verifyEmail = (token: string) => request<{ approval: boolean }>("POST", "/api/account/verify-email", { token });
export const resendVerification = () => request<void>("POST", "/api/account/verify-email/resend");

export interface Factor {
  id: number;
  kind: "totp" | "passkey";
  label: string;
  createdAt: number;
  lastUsedAt: number | null;
}

export interface Factors {
  factors: Factor[];
  recoveryCodesLeft: number;
  required: boolean; // the admin requires a second factor
}

export const listFactors = () => request<Factors>("GET", "/api/account/mfa");
// A fresh authenticator seed: base32 to type in, and the otpauth:// URI for a QR code.
export const totpSetup = () => request<{ secret: string; uri: string }>("POST", "/api/account/mfa/totp/setup");
// `password` (the derived auth key) is needed for the first factor only.
export const addTotp = (secret: string, code: string, label: string, password?: string) =>
  request<{ recoveryCodes: string[] | null }>("POST", "/api/account/mfa/totp", { secret, code, label, password });
// A challenge to make a passkey with; `password` as for addTotp.
export const passkeySetup = (password?: string) =>
  request<CreationOptionsJson>("POST", "/api/account/mfa/passkey/setup", { password });
// `credential`: what the browser made for that challenge (webauthn.ts).
export const addPasskey = (credential: unknown, label: string) =>
  request<{ recoveryCodes: string[] | null }>("POST", "/api/account/mfa/passkey", { credential, label });
export const removeFactor = (id: number) => request<void>("DELETE", `/api/account/mfa/${id}`);
export const regenerateRecoveryCodes = () =>
  request<{ recoveryCodes: string[] }>("POST", "/api/account/mfa/recovery-codes");

// Where the account may be used from, and where this request came from
// (null when the relay couldn't tell).
export interface AccountNetworks {
  allow: string[];
  deny: string[];
  address: string | null;
}

export const getNetworks = () => request<AccountNetworks>("GET", "/api/account/networks");
export const setNetworks = (allow: string[], deny: string[]) =>
  request<AccountNetworks>("PUT", "/api/account/networks", { allow, deny });

// Sign-ins from somewhere new that nobody answered yet, newest first. Never
// one about the session asking.
export interface SignInAlert {
  id: number;
  at: number; // unix seconds
  ip: string;
  userAgent: string | null;
  newAddress: boolean;
  newBrowser: boolean;
}

export const getSignInAlerts = () =>
  request<{ enabled: boolean; alerts: SignInAlert[] }>("GET", "/api/account/sign-in-alerts");
export const setSignInAlerts = (enabled: boolean) =>
  request<void>("PUT", "/api/account/sign-in-alerts", { enabled });
// `mine: false` ends every session but this one.
export const answerSignInAlert = (id: number, mine: boolean) =>
  request<void>("POST", `/api/account/sign-in-alerts/${id}`, { mine });

// How this account is told about its machines (relay/src/machine_alerts.rs).
export const getAlertWays = () => request<AlertWays>("GET", "/api/alert-ways");
export const addAlertWay = (kind: WayKind, name: string, address: string) =>
  request<{ id: string }>("POST", "/api/alert-ways", { kind, name, address });
// The code a new number was sent.
export const confirmAlertWay = (id: string, code: string) =>
  request<void>("POST", `/api/alert-ways/${id}/confirm`, { code });
export const removeAlertWay = (id: string) => request<void>("DELETE", `/api/alert-ways/${id}`);
export const testAlertWay = (id: string) => request<void>("POST", `/api/alert-ways/${id}/test`);
export const getOfflineAlert = (machineId: string) =>
  request<OfflineRule>("GET", `/api/machines/${machineId}/offline-alert`);
export const setOfflineAlert = (machineId: string, rule: OfflineRule) =>
  request<void>("PUT", `/api/machines/${machineId}/offline-alert`, rule);

export const revokeSession = (id: number) => request<void>("DELETE", `/api/sessions/${id}`);
export const revokeOtherSessions = () => request<void>("POST", "/api/sessions/revoke-others");

// A browser that signs in without a second factor, and where it last did.
export interface TrustedDevice {
  id: number;
  userAgent: string | null;
  ip: string;
  createdAt: number;
  lastUsedAt: number;
  expiresAt: number;
  current: boolean; // the browser this dashboard is in
}

export const listTrustedDevices = () => request<TrustedDevice[]>("GET", "/api/account/devices");
export const forgetTrustedDevice = (id: number) => request<void>("DELETE", `/api/account/devices/${id}`);
export const forgetTrustedDevices = () => request<void>("DELETE", "/api/account/devices");

// "Firefox on Windows" from a User-Agent string; good enough to tell
// sessions apart, not a full parser.
export function describeUserAgent(userAgent: string | null): string {
  if (userAgent === null) return "Unknown browser";
  const browsers: [RegExp, string][] = [
    [/^Hawk\//, "Hawk app"], // client/src/api.rs
    [/Edg\//, "Edge"],
    [/OPR\/|Opera/, "Opera"],
    [/Firefox\//, "Firefox"],
    [/Chrome\/|CriOS\//, "Chrome"],
    [/Safari\//, "Safari"],
  ];
  const systems: [RegExp, string][] = [
    [/Windows/, "Windows"],
    [/Android/, "Android"],
    [/iPhone|iPad|iPod/, "iOS"],
    [/Mac OS X|Macintosh/, "macOS"],
    [/CrOS/, "ChromeOS"],
    [/Linux/, "Linux"],
  ];
  const browser = browsers.find(([pattern]) => pattern.test(userAgent))?.[1];
  const system = systems.find(([pattern]) => pattern.test(userAgent))?.[1];
  if (browser === undefined && system === undefined) return userAgent.slice(0, 60);
  return [browser ?? "Unknown browser", system].filter(Boolean).join(" on ");
}

// The audit log: what this account did or had done to it, and everything on
// the machines it owns; the admin's covers everyone.
export const listActivity = (filter: ActivityFilter) =>
  request<ActivityPage>("GET", `/api/audit${activityQuery(filter)}`);
export const listAllActivity = (filter: ActivityFilter) =>
  request<ActivityPage>("GET", `/api/admin/audit${activityQuery(filter)}`);

// Everyone's machines, for those who run the relay; null when its settings
// don't show them (relay/src/sight.rs).
export interface ListedMachine {
  name: string;
  owner: string;
  online: boolean;
  lastSeenAt: number | null; // null if it's online, or never was
  version: string | null; // while it's online
  viewers: number | null; // null when what's done on machines isn't shown
}

export const listEveryMachine = () => request<ListedMachine[] | null>("GET", "/api/admin/machines");

// Who runs the relay (relay/src/relay_groups.rs).
export interface RelayGroup {
  id: number;
  name: string;
  permissions: string[];
  people: { id: number; email: string }[];
}

export interface RelayGroups {
  permissions: RelayPermission[];
  groups: RelayGroup[];
}

const GROUPS = "/api/admin/groups";
export const listRelayGroups = () => request<RelayGroups>("GET", GROUPS);
export const createRelayGroup = (name: string, permissions: string[]) =>
  request<RelayGroups>("POST", GROUPS, { name, permissions });
export const updateRelayGroup = (id: number, name: string, permissions: string[]) =>
  request<RelayGroups>("PUT", `${GROUPS}/${id}`, { name, permissions });
export const removeRelayGroup = (id: number) => request<RelayGroups>("DELETE", `${GROUPS}/${id}`);
export const addToRelayGroup = (id: number, email: string) =>
  request<RelayGroups>("POST", `${GROUPS}/${id}/people`, { email });
export const removeFromRelayGroup = (id: number, person: number) =>
  request<void>("DELETE", `${GROUPS}/${id}/people/${person}`);

export const listUsers = () => request<AdminUserRow[]>("GET", "/api/admin/users");
export const setUserDisabled = (id: number, disabled: boolean) =>
  request<void>("POST", `/api/admin/users/${id}/disabled`, { disabled });
// Those who asked for an account and wait for an answer.
export interface AskingRow {
  id: number;
  email: string;
  note: string | null; // what they say about themselves
  askedAt: number;
  confirmed: boolean; // their address is, or doesn't have to be
}

export const listAsking = () => request<{ open: boolean; asking: AskingRow[] }>("GET", "/api/admin/asking");
export const approveAsking = (id: number) => request<void>("POST", `/api/admin/asking/${id}`);
export const refuseAsking = (id: number) => request<void>("DELETE", `/api/admin/asking/${id}`);
export const listInvites = () => request<PendingInvite[]>("GET", "/api/admin/invites");
export const createInvite = () => request<CreatedInvite>("POST", "/api/admin/invites");
export const deleteInvite = (id: number) => request<void>("DELETE", `/api/admin/invites/${id}`);
export const resetUserMfa = (id: number) => request<void>("POST", `/api/admin/users/${id}/reset-mfa`);
export const clearUserNetworks = (id: number) => request<void>("DELETE", `/api/admin/users/${id}/networks`);

// What one account can take up: each limit as it is for it, `start` being
// everyone's. Null puts one back to that.
export const getAccountLimits = (id: number) => request<RelaySetting[]>("GET", `/api/admin/users/${id}/limits`);
export const changeAccountLimits = (id: number, changes: Record<string, string | null>) =>
  request<RelaySetting[]>("PUT", `/api/admin/users/${id}/limits`, changes);

export const getRelaySettings = () => request<RelaySettings>("GET", "/api/admin/settings");
// By their ids; null for what one is until somebody changes it.
export const changeRelaySettings = (changes: Record<string, string | null>) =>
  request<RelaySettings>("PUT", "/api/admin/settings", changes);

// What it recommends to whoever installs a machine, for anyone.
export const getRecommended = async (): Promise<Said> =>
  stricter((await request<{ settings: Said }>("GET", "/api/recommended")).settings);

export interface EnrollmentCode {
  code: string; // made in this browser; the relay only ever sees its hash
  expiresAt: number;
  relayPin: string | null; // the relay's TLS key pin; null when serving without TLS
}

// A statement and its signer's signature (base64), as the relay stores it.
export interface SignedStatement {
  statement: string;
  signature: string;
}

// Scripts the account keeps, sealed (scripts/saved.ts).
export interface SealedScript {
  id: string;
  version: number;
  sealed: string;
}

const savedPath = (id: string) => `/api/account/scripts/${encodeURIComponent(id)}`;

export const savedScripts = () => request<SealedScript[]>("GET", "/api/account/scripts");
// `replaces` is the version it was made from; null for a new one.
export const saveScript = (id: string, sealed: string, replaces: number | null) =>
  request<{ version: number }>("PUT", savedPath(id), { sealed, replaces });
export const removeSavedScript = (id: string) => request<void>("DELETE", savedPath(id));

// How scripts went, sealed by the machines (scripts/copies.ts).
export interface SealedResult {
  machine: string;
  run: string;
  key: string;
  about: string;
  size: number; // bytes of output, sealed
}

const resultsPath = "/api/account/results";

export const scriptResults = () => request<SealedResult[]>("GET", resultsPath);
export const scriptResult = (machine: string, run: string) =>
  request<{ output: string }>("GET", `${resultsPath}/${encodeURIComponent(machine)}/${encodeURIComponent(run)}`);
// Every machine's.
export const removeScriptResults = (run: string) =>
  request<void>("DELETE", `${resultsPath}/${encodeURIComponent(run)}`);

const machinePath = (id: string) => `/api/machines/${encodeURIComponent(id)}`;

// A script for a machine that's off, sealed and signed (scripts/waiting.ts).
export interface LeftScript {
  statement: string;
  signature: string;
  sealed: string;
  key: string;
  about: string;
}

export interface WaitingScript {
  machine: string;
  run: string;
  key: string;
  about: string;
  until: number; // unix seconds
  problem: string | null;
}

export const waitingScripts = () =>
  request<{ mailboxes: { machine: string; statement: string; signature: string }[]; scripts: WaitingScript[] }>(
    "GET",
    "/api/account/waiting",
  );
export const leaveScript = (machine: string, run: string, script: LeftScript) =>
  request<void>("PUT", `${machinePath(machine)}/waiting/${encodeURIComponent(run)}`, script);
export const removeWaitingScript = (machine: string, run: string) =>
  request<void>("DELETE", `${machinePath(machine)}/waiting/${encodeURIComponent(run)}`);

export interface FleetEntry {
  id: string;
  number: number; // of its newest change
  mine: boolean;
  used: string[]; // if it's mine: the shares for one visit that had it
}

const fleetPath = (id: string) => `/api/fleets/${encodeURIComponent(id)}/changes`;

// This account's own, and those it has access to something in (lists.ts).
export const fleets = () => request<FleetEntry[]>("GET", "/api/fleets");
export const createFleet = (first: SignedStatement) => request<FleetEntry>("POST", "/api/fleets", first);
// The company this account still has to make the fleet of.
export const getCompany = () => request<Company | null>("GET", "/api/company");
export const forgetCompany = () => request<void>("DELETE", "/api/company");
export const fleetChanges = (id: string, after: number) =>
  request<SignedStatement[]>("GET", `${fleetPath(id)}?after=${after}`);
export const changeFleet = (id: string, change: SignedStatement, ask: boolean) =>
  request<void>("POST", fleetPath(id), change, ask);

// What a setup file has besides its key. Refused to whoever can't add machines
// there.
export const fleetSetup = (id: string) =>
  request<Pick<EnrollmentCode, "relayPin">>("GET", `/api/fleets/${encodeURIComponent(id)}/setup`);

export const registerEnrollmentCode = (codeHash: string, fleet: string, into: string, fleetBinding: string) =>
  request<Omit<EnrollmentCode, "code">>("POST", "/api/machines/enroll", { codeHash, fleet, into, fleetBinding });
export const renameMachine = (id: string, name: string) => request<void>("PATCH", machinePath(id), { name });
export const tagMachine = (id: string, tags: string[]) => request<void>("PUT", `${machinePath(id)}/tags`, { tags });
// One that was enrolled and isn't in a fleet yet.
export const removeNewMachine = (id: string) => request<void>("DELETE", machinePath(id));

export function inviteUrl(token: string): string {
  return relayPageUrl(`/invite/${token}`);
}

const pad = (value: number): string => String(value).padStart(2, "0");

// "2026-10-08 14:32", local time: fixed width, so columns of them line up.
export function formatTime(unixSeconds: number): string {
  const date = new Date(unixSeconds * 1000);
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

// "4m ago", "3h ago", "12d ago".
export function formatAgo(unixSeconds: number, now = Date.now()): string {
  const seconds = Math.max(0, Math.floor(now / 1000 - unixSeconds));
  if (seconds < 60) return "just now";
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ago`;
  if (seconds < 86_400) return `${Math.floor(seconds / 3600)}h ago`;
  return `${Math.floor(seconds / 86_400)}d ago`;
}

// "02:14:07", or "3d 02:14:07" past a day.
export function formatElapsed(seconds: number): string {
  const total = Math.max(0, Math.floor(seconds));
  const days = Math.floor(total / 86_400);
  const clock = `${pad(Math.floor((total % 86_400) / 3600))}:${pad(Math.floor((total % 3600) / 60))}:${pad(total % 60)}`;
  return days > 0 ? `${days}d ${clock}` : clock;
}

// Short form for share windows: just the time today, the date otherwise.
export function formatShortTime(unixSeconds: number): string {
  const date = new Date(unixSeconds * 1000);
  const time = date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  if (date.toDateString() === new Date().toDateString()) return time;
  return `${date.toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" })} ${time}`;
}

// "until 14:30 · one visit": a share's limits, empty if it has none.
export function describeLimits(limits: { from: number | null; until: number | null; once: boolean }): string {
  const parts: string[] = [];
  if (limits.from !== null && limits.from > Date.now() / 1000) parts.push(`from ${formatShortTime(limits.from)}`);
  if (limits.until !== null) parts.push(`until ${formatShortTime(limits.until)}`);
  if (limits.once) parts.push("one visit");
  return parts.join(" · ");
}
