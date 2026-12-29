// Scripts left on the relay for machines that are off, until they're back.
// Each machine signs a key to seal them for, its mailbox, and whoever leaves
// one signs what they sealed. client/src/waiting.rs has the formats, and
// what they're for: change them together.
import * as api from "../api.js";
import type { Machine } from "../protocol.js";
import {
  aesKey,
  concat,
  exchange,
  exportPublicKey,
  fromBase64,
  fromUtf8,
  generateExchangeKey,
  hkdf,
  isPublicKey,
  parseStatement,
  seal,
  sha256,
  sign,
  statement,
  toBase64,
  unseal,
  utf8,
  verify,
} from "../security/crypto.js";
import { trustMachine } from "../security/e2e.js";
import type { Identity } from "../security/keys.js";
import { boundTo, handKey, openKey } from "./copies.js";
import type { Account } from "../accounts.js";
import { type RunRecord, parseRun } from "./protocol.js";

export interface Mailbox {
  key: Uint8Array<ArrayBuffer>;
  scripts: string[]; // the kinds it runs; none when it takes none
}

// What's left, but for its id.
export interface Left {
  name: string;
  language: string;
  minutes: number;
  account: Account;
  script: string;
}

// One of this account's that a machine hasn't taken.
export interface Waiting {
  machineId: string;
  id: string;
  run: RunRecord | null; // null if this browser can't open what it is
  until: number; // unix seconds
  problem: string | null; // why it came to nothing, if it did
}

// Null unless the machine signed it, with a key that's trusted already.
export async function readMailbox(
  machineId: string,
  machineKey: Uint8Array<ArrayBuffer>,
  signed: { statement: string; signature: string },
): Promise<Mailbox | null> {
  if (!(await verify(machineKey, signed.statement, fromBase64(signed.signature)))) return null;
  const fields = parseStatement(signed.statement, "hawk-mailbox-v1");
  if (fields?.get("machine") !== machineId) return null;
  const key = fromBase64(fields.get("key") ?? "");
  const scripts = (fields.get("scripts") ?? "").split(",").filter((kind) => kind !== "");
  return isPublicKey(key) ? { key, scripts } : null;
}

// Without the account's store key, it goes with nothing to know it by, and
// asks for no copy of its results.
export async function sealLeft(
  identity: Identity,
  storeKey: CryptoKey | undefined,
  machineId: string,
  mailbox: Mailbox,
  run: string,
  left: Left,
  now: number, // unix milliseconds
  until: number, // unix seconds
): Promise<api.LeftScript> {
  const viewer = toBase64(identity.publicKey);
  const { name, language, minutes, account, script } = left;
  const terms = { name, language, minutes, account };
  const handed = storeKey === undefined ? null : await handKey(storeKey, machineId);
  const known = { id: run, ...terms, state: "waiting", sent: now, length: 0, until };
  const about =
    handed === null
      ? ""
      : toBase64(await seal(await aesKey(fromBase64(handed.key)), utf8(JSON.stringify(known)), boundTo(run, "waiting")));

  const header = utf8(JSON.stringify({ ...terms, ...(handed !== null && { copy: handed }) }));
  const length = new Uint8Array(4);
  new DataView(length.buffer).setUint32(0, header.length);
  const pair = await generateExchangeKey();
  const oneOff = await exportPublicKey(pair.publicKey);
  const shared = await exchange(pair.privateKey, mailbox.key);
  const key = await aesKey(await hkdf(shared, await sha256(concat(oneOff, mailbox.key)), "hawk-waiting-v1", 32));
  const bound = utf8(`hawk-waiting-v1\0${machineId}\0${viewer}\0${run}`);
  const sealed = concat(oneOff, await seal(key, concat(length, header, utf8(script)), bound));

  const text = statement("hawk-waiting-v1", [
    ["machine", machineId],
    ["viewer", viewer],
    ["run", run],
    ["hash", toBase64(await sha256(sealed))],
    ["issued", String(now)],
    ["not_after", String(until)],
  ]);
  const signature = toBase64(await sign(identity.privateKey, text));
  return { statement: text, signature, sealed: toBase64(sealed), key: handed?.sealed ?? "", about };
}

export async function openAbout(
  storeKey: CryptoKey,
  { machine, run, key, about }: Pick<api.WaitingScript, "machine" | "run" | "key" | "about">,
): Promise<RunRecord | null> {
  try {
    const opened = await unseal(await openKey(storeKey, machine, key), fromBase64(about), boundTo(run, "waiting"));
    const record = parseRun(JSON.parse(fromUtf8(opened)));
    return record?.id === run ? record : null;
  } catch {
    return null; // sealed for a key this account had before, or without one
  }
}

// What the relay holds for this account. `key` is what the account's own
// things are sealed with, once this browser has it.
export class WaitingScripts {
  private boxes = new Map<string, { signature: string; mailbox: Mailbox | null }>();

  constructor(
    private readonly identity: Identity,
    private readonly key: () => CryptoKey | undefined,
  ) {}

  // Null from a relay that's too old to hold any.
  async load(machines: readonly Machine[]): Promise<{ kinds: Map<string, string[]>; waiting: Waiting[] } | null> {
    const listed = await api.waitingScripts().catch((error: unknown) => {
      if (error instanceof api.ApiError && error.status === 404) return null;
      throw error;
    });
    if (listed === null) return null;
    const boxes = await Promise.all(
      listed.mailboxes.map(async (signed) => {
        const machine = machines.find(({ id }) => id === signed.machine);
        const before = this.boxes.get(signed.machine);
        if (before?.signature === signed.signature) return [signed.machine, before] as const;
        const trust = machine === undefined ? null : await trustMachine(this.identity, machine);
        const mailbox = trust?.ok === true ? await readMailbox(signed.machine, trust.machineKey, signed) : null;
        return [signed.machine, { signature: mailbox === null ? "" : signed.signature, mailbox }] as const;
      }),
    );
    this.boxes = new Map(boxes);
    const storeKey = this.key();
    const waiting = await Promise.all(
      listed.scripts.map(async (row) => ({
        machineId: row.machine,
        id: row.run,
        run: storeKey === undefined ? null : await openAbout(storeKey, row),
        until: row.until,
        problem: row.problem,
      })),
    );
    return { kinds: new Map(boxes.map(([id, { mailbox }]) => [id, mailbox?.scripts ?? []])), waiting };
  }

  async leave(machineId: string, run: string, left: Left, until: number): Promise<void> {
    const mailbox = this.boxes.get(machineId)?.mailbox ?? null;
    if (mailbox === null) throw new Error("It's off, and hasn't said where to leave scripts for it.");
    const sealed = await sealLeft(this.identity, this.key(), machineId, mailbox, run, left, Date.now(), until);
    await api.leaveScript(machineId, run, sealed);
  }

  remove(machineId: string, run: string): Promise<void> {
    return api.removeWaitingScript(machineId, run);
  }
}
