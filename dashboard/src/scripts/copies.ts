// Copies of how scripts went, which machines leave on the relay for whoever
// sent them, to read while the machines are off. How they're sealed is
// client-core/src/results.rs's too: change them together.
import * as api from "../api.js";
import { aesKey, fromBase64, fromUtf8, seal, toBase64, unseal, utf8 } from "../security/crypto.js";
import { type RunRecord, parseRun } from "./protocol.js";

// What a machine is handed to seal one with: a key made for that alone, and
// the same sealed for this account, which goes along with the copy.
export interface Handed {
  key: string;
  sealed: string;
}

export interface Copy {
  machineId: string;
  run: RunRecord;
  read: () => Promise<Uint8Array>; // the output, from the relay
}

const keyBoundTo = (machineId: string): Uint8Array<ArrayBuffer> => utf8(`hawk-result-key-v1\0${machineId}`);
export const boundTo = (run: string, part: "about" | "output" | "waiting"): Uint8Array<ArrayBuffer> =>
  utf8(`hawk-result-v1\0${part}\0${run}`);

export async function handKey(storeKey: CryptoKey, machineId: string): Promise<Handed> {
  const key = crypto.getRandomValues(new Uint8Array(32));
  return { key: toBase64(key), sealed: toBase64(await seal(storeKey, key, keyBoundTo(machineId))) };
}

export const openKey = async (storeKey: CryptoKey, machineId: string, sealed: string): Promise<CryptoKey> =>
  aesKey(await unseal(storeKey, fromBase64(sealed), keyBoundTo(machineId)));

async function open(storeKey: CryptoKey, row: api.SealedResult): Promise<Copy | null> {
  try {
    const key = await openKey(storeKey, row.machine, row.key);
    const run = parseRun(JSON.parse(fromUtf8(await unseal(key, fromBase64(row.about), boundTo(row.run, "about")))));
    if (run === null || run.id !== row.run) return null;
    const read = async (): Promise<Uint8Array> => {
      const { output } = await api.scriptResult(row.machine, row.run);
      return unseal(key, fromBase64(output), boundTo(row.run, "output"));
    };
    return { machineId: row.machine, run, read };
  } catch {
    return null; // sealed for a key this account had before, or damaged
  }
}

// What the relay keeps for this account. `key` is what the account's own
// things are sealed with, once this browser has it.
export class Copies {
  private supported: boolean | null = null; // until it's been asked

  constructor(private readonly key: () => CryptoKey | undefined) {}

  // Those that open. None from a relay that's too old to keep any, or isn't
  // set up to.
  async load(): Promise<Copy[]> {
    const key = this.key();
    if (key === undefined) return [];
    const rows = await api.scriptResults().catch((error: unknown) => {
      if (error instanceof api.ApiError && error.status === 404) return null;
      throw error;
    });
    this.supported = rows !== null;
    const copies = await Promise.all((rows ?? []).map((row) => open(key, row)));
    return copies.filter((copy) => copy !== null);
  }

  // Null when no copy could be kept, or read again.
  async hand(machineId: string): Promise<Handed | null> {
    if (this.supported === null) await this.load();
    const key = this.key();
    return key === undefined || this.supported !== true ? null : handKey(key, machineId);
  }

  remove(run: string): Promise<void> {
    return api.removeScriptResults(run);
  }
}
