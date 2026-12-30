// The enrolment key in a setup file for many machines, made in this browser
// (client/src/enrollment.rs says more): `hawk-key-1.FLEET.FIRST.KEY`, with the
// top fleet's id, the SHA-256 of its first change, and x, y and the private
// value of a P-256 key, in URL-safe base64.
import type { SignedStatement } from "../api.js";
import {
  concat,
  exportPrivateKey,
  exportPublicKey,
  generateSigningKey,
  privateValue,
  sha256,
  toBase64,
  toBase64Url,
  utf8,
} from "./crypto.js";

export interface SetupKey {
  // What goes in the file, and nowhere else.
  text: string;
  // What goes in the fleet's list (base64).
  publicKey: string;
}

export async function makeSetupKey(fleet: string, first: SignedStatement): Promise<SetupKey> {
  const pair = await generateSigningKey();
  const point = await exportPublicKey(pair.publicKey);
  return keyText(fleet, first, point, await privateValue(await exportPrivateKey(pair.privateKey)));
}

export async function keyText(
  fleet: string,
  first: Pick<SignedStatement, "statement">,
  point: Uint8Array<ArrayBuffer>,
  value: Uint8Array<ArrayBuffer>,
): Promise<SetupKey> {
  const hash = await sha256(utf8(first.statement));
  const text = `hawk-key-1.${fleet}.${toBase64Url(hash)}.${toBase64Url(concat(point.slice(1), value))}`;
  return { text, publicKey: toBase64(point) };
}
