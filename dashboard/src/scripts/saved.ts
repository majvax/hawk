// Scripts the account keeps on the relay, which can't read them. How they're
// sealed is client/src/saved.rs's too: change them together.
import { type Account, accountOf } from "../accounts.js";
import * as api from "../api.js";
import { concat, fromBase64, fromUtf8, seal, toBase64, unseal, utf8 } from "../security/crypto.js";

// What the form is filled in with.
export interface Terms {
  name: string;
  language: string;
  minutes: number;
  account: Account;
  script: string;
}

export interface Saved extends Terms {
  id: string;
  version: number;
  at: number; // when it was saved, as whoever saved it says
}

// One that doesn't open: another key's, or damaged.
export interface Unreadable {
  id: string;
  version: number;
}

const boundTo = (id: string): Uint8Array<ArrayBuffer> => utf8(`hawk-saved-script-v1\0${id}`);

export async function sealSaved(key: CryptoKey, id: string, terms: Terms, at: number): Promise<string> {
  const { name, language, minutes, account, script } = terms;
  const header = utf8(JSON.stringify({ name, language, minutes, account, at }));
  const length = new Uint8Array(4);
  new DataView(length.buffer).setUint32(0, header.length);
  return toBase64(await seal(key, concat(length, header, utf8(script)), boundTo(id)));
}

// Throws if it isn't what was sealed as this one.
export async function openSaved(key: CryptoKey, id: string, sealed: string): Promise<Terms & { at: number }> {
  const plain = await unseal(key, fromBase64(sealed), boundTo(id));
  const length = new DataView(plain.buffer, plain.byteOffset, plain.byteLength).getUint32(0);
  if (4 + length > plain.length) throw new Error("it's cut short");
  const header = JSON.parse(fromUtf8(plain.subarray(4, 4 + length))) as Record<string, unknown>;
  const { name, language, minutes, account, at } = header;
  return {
    name: typeof name === "string" ? name : "Script",
    language: typeof language === "string" ? language : "shell",
    minutes: typeof minutes === "number" ? minutes : 10,
    account: accountOf(account),
    script: fromUtf8(plain.subarray(4 + length)),
    at: typeof at === "number" ? at : 0,
  };
}

export const newSavedId = (): string => crypto.randomUUID().replaceAll("-", "");

// By name; without the key none of them open. Null from a relay that's too old
// to keep any.
export async function loadSaved(key: CryptoKey | null): Promise<{ saved: Saved[]; unreadable: Unreadable[] } | null> {
  const rows = await api.savedScripts().catch((error: unknown) => {
    if (error instanceof api.ApiError && error.status === 404) return null;
    throw error;
  });
  if (rows === null) return null;
  const saved: Saved[] = [];
  const unreadable: Unreadable[] = [];
  for (const { id, version, sealed } of rows) {
    try {
      if (key === null) throw new Error("no key");
      saved.push({ id, version, ...(await openSaved(key, id, sealed)) });
    } catch {
      unreadable.push({ id, version });
    }
  }
  return { saved: saved.sort((a, b) => a.name.localeCompare(b.name)), unreadable };
}
