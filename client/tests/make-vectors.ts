// Makes vectors.json: what the dashboard's own code sends and accepts, for
// the Rust client to be held to. Checked by both sides
// (client/src/session/tests.rs and dashboard/src/security/clientVectors.test.ts).
// The keys in it are made here and used nowhere else.
//
//   bun client/tests/make-vectors.ts
//
// Only needed when a format changes: every run makes new keys.
import { writeFileSync } from "node:fs";

import {
  aesEncrypt,
  aesKey,
  concat,
  exchange,
  exportPrivateKey,
  exportPublicKey,
  fingerprint,
  fromBase64,
  generateExchangeKey,
  generateSigningKey,
  hkdf,
  privateValue,
  seal,
  sha256,
  sign,
  statement,
  toBase64,
  utf8,
} from "../../dashboard/src/security/crypto.js";

(globalThis as { window?: unknown }).window ??= globalThis;
const { ViewSession, binding, codeHash, fleetBinding } = await import("../../dashboard/src/security/e2e.js");
const { Fleet, createFleet } = await import("../../dashboard/src/security/fleet.js");
const { shareFields } = await import("../../dashboard/src/security/lists.js");
const { signUp, storeKeyOf } = await import("../../dashboard/src/security/keys.js");
const { sealSaved } = await import("../../dashboard/src/scripts/saved.js");
const { boundTo, handKey } = await import("../../dashboard/src/scripts/copies.js");
const { sealLeft } = await import("../../dashboard/src/scripts/waiting.js");

// --- An account, as signUp uploads it --------------------------------------

const email = " Someone@Example.com ";
const password = "correct horse battery stäple";
let upload: Record<string, unknown> = {};
// Its private key, which signUp keeps to itself.
let accountKey = new Uint8Array(0);
const exportKey = crypto.subtle.exportKey.bind(crypto.subtle);
crypto.subtle.exportKey = (async (format: "pkcs8", key: CryptoKey) => {
  const exported = await exportKey(format, key);
  if (format === "pkcs8") accountKey = new Uint8Array(exported);
  return exported;
}) as typeof crypto.subtle.exportKey;
globalThis.fetch = (async (_url: string, init: RequestInit) => {
  upload = JSON.parse(init.body as string) as Record<string, unknown>;
  return Response.json({ id: 1, email });
}) as unknown as typeof fetch;
// It then fails to store the key, for want of IndexedDB; the upload is all
// that's needed.
await signUp("invite", email, password).catch(() => {});
if (typeof upload.wrappedKey !== "string") throw new Error("signUp sent no key");
crypto.subtle.exportKey = exportKey as typeof crypto.subtle.exportKey;

// --- A script it saved -----------------------------------------------------

const keep = { name: "Nightly bäckup", language: "powershell", minutes: 30, system: true, script: "Get-Date\n# é\n" };
const saved = {
  id: "0123456789abcdef",
  // For the dashboard's own test, which has no other way to it.
  privateKey: toBase64(accountKey),
  header: { name: keep.name, language: keep.language, minutes: 30, account: "system", at: 1_800_000_000_000 },
  script: keep.script,
  sealed: await sealSaved(await storeKeyOf(accountKey), "0123456789abcdef", keep, 1_800_000_000_000),
};

// --- How a script went, with this script as the machine --------------------

const handed = await handKey(await storeKeyOf(accountKey), "machine-1");
const resultKey = await aesKey(fromBase64(handed.key));
const about = { id: "run-1", name: "Nightly bäckup", state: "done", code: 3, length: 13, from: 0 };
const result = {
  machine: "machine-1",
  run: "run-1",
  handed,
  about,
  output: "it failed: é\n",
  sealedAbout: toBase64(await seal(resultKey, utf8(JSON.stringify(about)), boundTo("run-1", "about"))),
  sealedOutput: toBase64(await seal(resultKey, utf8("it failed: é\n"), boundTo("run-1", "output"))),
};

// --- A view, with this script as the machine -------------------------------

const machine = "machine-1";
const viewerKeys = await generateSigningKey();
const machineKeys = await generateSigningKey();
const viewerKey = await exportPublicKey(viewerKeys.publicKey);
const machineKey = await exportPublicKey(machineKeys.publicKey);
const identity = { userId: 1, email, privateKey: viewerKeys.privateKey, publicKey: viewerKey };

// The session's exchange key can't be read out of it, so it's made readable
// here, for this file alone.
const subtle = crypto.subtle as unknown as { generateKey: (...args: unknown[]) => Promise<CryptoKeyPair> };
const generateKey = subtle.generateKey.bind(crypto.subtle);
subtle.generateKey = (algorithm, _extractable, usages) => generateKey(algorithm, true, usages);
const session = await ViewSession.start(identity, machine, { machineKey, number: 3 });
subtle.generateKey = generateKey;
const viewerExchange = (session as unknown as { exchangeKey: CryptoKeyPair }).exchangeKey;
const machineExchange = await generateExchangeKey();
const shared = await exchange(machineExchange.privateKey, await exportPublicKey(viewerExchange.publicKey));
const joinHash = await sha256(utf8(session.join.statement));
const keys = await hkdf(shared, joinHash, "hawk-session-v1", 288);
const key = (index: number): Promise<CryptoKey> => aesKey(keys.slice(index * 32, index * 32 + 32));

const streamKeyId = 0x01020304;
const streamKey = await sha256(utf8("a stream key"));
const wrappedKey = toBase64(
  await seal(await key(1), concat(new Uint8Array([1, 2, 3, 4]), streamKey), utf8("hawk-stream-key-v1")),
);
const accept = statement("hawk-accept-v1", [
  ["machine", machine],
  ["join", toBase64(joinHash)],
  ["permissions", "*,*@*"],
  ["ephemeral", toBase64(await exportPublicKey(machineExchange.publicKey))],
]);
const answer = { statement: accept, signature: toBase64(await sign(machineKeys.privateKey, accept)), wrappedKey };
await session.accept(answer);

const counted = (counter: number): Uint8Array<ArrayBuffer> => {
  const bytes = new Uint8Array(12);
  new DataView(bytes.buffer).setBigUint64(0, BigInt(counter));
  return bytes;
};

async function frame(flags: number, timestamp: number, counter: number, text: string) {
  const header = new Uint8Array(14);
  header.set([2, flags]);
  new DataView(header.buffer).setBigInt64(2, BigInt(timestamp), true);
  new DataView(header.buffer).setUint32(10, streamKeyId);
  const iv = counted(counter);
  const sealed = await aesEncrypt(await aesKey(streamKey), iv, utf8(text), header);
  return { flags, timestamp, text, bytes: toBase64(concat(header, iv, sealed)) };
}

// Everything the viewer sends, in order: one counter numbers all of it.
const input = [
  { kind: "mouse_move", x: 0.25, y: 0.5 },
  { kind: "mouse_button", button: "right", down: true },
  { kind: "wheel", dx: 0, dy: -120 },
  { kind: "key", code: "KeyA", down: false },
  { kind: "text", text: 'é"😀' },
  { kind: "chord", text: "c", modifiers: 1 },
] as const;
const inputs = [];
for (const event of input) inputs.push({ json: JSON.stringify(event), sealed: await session.sealInput(event) });

const requests = [
  { kind: "clipboard", text: "\u0001héllo", sealed: await session.sealClipboard("héllo") },
  { kind: "clipboard", text: "\u0002", sealed: await session.sealClipboard(null) },
  { kind: "power", text: "\u0003", sealed: await session.sealPower("restart") },
  { kind: "audio_devices", text: "", sealed: await session.sealAudioList() },
  { kind: "audio_select", text: "{id}", sealed: await session.sealAudioSelect("{id}") },
  { kind: "config_get", text: "", sealed: await session.sealConfigGet() },
  {
    kind: "config_set",
    text: '{"version":"v","changes":{"a":1}}',
    sealed: await session.sealConfigSet({ version: "v", changes: { a: 1 } }),
  },
  { kind: "quality", text: "auto", sealed: await session.sealQuality("auto") },
  { kind: "display", text: "DISPLAY2", sealed: await session.sealDisplay("DISPLAY2") },
  { kind: "sas", text: "", sealed: await session.sealSas() },
  { kind: "end_process", text: '{"pid":7,"started":8}', sealed: await session.sealEndProcess({ pid: 7, started: 8 }) },
];

const header = { path: "C:\\é" };
const messages = [
  { kind: "file", op: 1, header, text: "data", sealed: await session.sealFile(1, header, utf8("data")) },
  { kind: "shell", op: 2, header, text: "", sealed: await session.sealShell(2, header) },
  { kind: "metrics", op: 3, header, text: "", sealed: await session.sealMetrics(3, header) },
  { kind: "clipboard_image", op: 4, header, text: "", sealed: await session.sealClipboardImage(4, header) },
  {
    kind: "clipboard_image_put",
    op: 5,
    header,
    text: "png",
    sealed: await session.sealClipboardImagePut(5, header, utf8("png")),
  },
];

// And what the machine sends, each kind under its key.
async function reply(kind: string, keyIndex: number, counter: number, context: string, plain: Uint8Array) {
  const sealed = await aesEncrypt(await key(keyIndex), counted(counter), new Uint8Array(plain), utf8(context));
  return { kind, sealed: toBase64(concat(counted(counter).slice(0, 8), sealed)) };
}
const json = utf8(JSON.stringify(header));
const message = concat(new Uint8Array([9, 0, json.length]), json, utf8("data"));
const ended = '{"pid":7,"started":8,"name":"a.exe","error":""}';
const replies = [
  { ...(await reply("clipboard", 2, 1, "hawk-clipboard-v1", utf8("\u0004copied"))), text: "\u0004copied" },
  { ...(await reply("sas", 2, 2, "hawk-sas-v1", utf8("\u0002no"))), text: "\u0002no" },
  { ...(await reply("end_process", 2, 3, "hawk-end-process-v1", utf8(`\u0001${ended}`))), text: `\u0001${ended}` },
];
const messageReplies = [
  await reply("clipboard_image_reply", 2, 4, "hawk-clipboard-image-reply-v1", message),
  await reply("file", 3, 1, "hawk-file-v1", message),
  await reply("shell", 4, 1, "hawk-shell-v1", message),
  await reply("metrics", 5, 1, "hawk-metrics-v1", message),
  await reply("audio", 6, 1, "hawk-audio-v1", message),
  await reply("config", 7, 1, "hawk-config-v1", message),
  await reply("clipboard_image", 8, 1, "hawk-clipboard-image-v1", message),
].map((entry) => ({ ...entry, op: 9, header, text: "data" }));

// --- The fleet it's in, and sharing it ---------------------------------------

const owner = toBase64(viewerKey);
const signed = async (text: string) => ({ statement: text, signature: toBase64(await sign(viewerKeys.privateKey, text)) });
const share = {
  id: "share-1",
  machine,
  person: toBase64(await exportPublicKey((await generateSigningKey()).publicKey)),
  address: "someone@example.com",
  permissions: ["files.get", "screen.watch", "terminal.open@user"],
  from: null,
  until: 1_800_000_000,
  once: true,
};
const changes = [await signed(createFleet("home", owner, "o@example.com", "Home", 1_700_000_000))];
const fleet = await Fleet.start(changes[0]!);
const add = async (kind: string, fields: [string, string][]): Promise<void> => {
  changes.push(await signed(fleet.next(owner, 1_700_000_000, kind, fields)));
  await fleet.add(changes.at(-1)!);
};
await add("add-machine", [["id", machine], ["key", toBase64(machineKey)], ["into", "home"]]);
await add("share", shareFields(fleet, share));

// --- Adding it ----------------------------------------------------------------

const code = "01234-56789-ABCDE-FGHJK-MNPQR";
const enrollment = {
  code,
  hash: await codeHash(code),
  fleetBinding: await fleetBinding(code, changes[0]!),
  machineBinding: toBase64(await binding(code, "hawk-enroll-machine-v1", machineKey)),
};

// --- A script left for that machine while it was off -------------------------

const box = await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, ["deriveBits"]);
const boxKey = await exportPublicKey(box.publicKey);
const signedBox = statement("hawk-mailbox-v1", [
  ["machine", machine],
  ["key", toBase64(boxKey)],
  ["scripts", "shell,powershell"],
  ["issued", "1800000000000"],
]);
const me = { publicKey: viewerKey, privateKey: viewerKeys.privateKey } as Parameters<typeof sealLeft>[0];
const left = { name: "Nightly bäckup", language: "powershell", minutes: 30, system: true, script: "Get-Date\n# é\n" };
const store = await storeKeyOf(accountKey);
const sealedLeft = await sealLeft(me, store, machine, { key: boxKey, scripts: [] }, "run-2", left, 1_800_000_000_000, 1_800_086_400);
const waiting = {
  machine,
  // The private value, as machines keep it, and what it comes to with this
  // one's one-off key.
  mailboxPrivate: toBase64(await privateValue(await exportPrivateKey(box.privateKey))),
  mailboxKey: toBase64(boxKey),
  mailbox: { statement: signedBox, signature: toBase64(await sign(machineKeys.privateKey, signedBox)) },
  shared: toBase64(await exchange(box.privateKey, fromBase64(sealedLeft.sealed).slice(0, 65))),
  run: "run-2",
  viewer: toBase64(viewerKey),
  left,
  until: 1_800_086_400,
  ...sealedLeft,
};

const vectors = {
  account: {
    email,
    password,
    iterations: upload.iterations,
    authKey: upload.password,
    publicKey: upload.publicKey,
    wrappedKey: upload.wrappedKey,
  },
  saved,
  result,
  waiting,
  machine: {
    id: machine,
    publicKey: toBase64(machineKey),
    fingerprint: await fingerprint(machineKey),
    ownerPublicKey: owner,
  },
  enrollment,
  fleet: changes,
  share: { ...share, permissions: share.permissions.join(",") },
  view: {
    join: session.join,
    // The viewer's half for the dashboard, and what both halves come to for
    // ring, which won't import one.
    exchangePrivateKey: toBase64(await exportPrivateKey(viewerExchange.privateKey)),
    shared: toBase64(shared),
    answer,
    frames: [await frame(1, 1_700_000_000_123_456, 1, "a keyframe"), await frame(2, -5, 2, "some sound")],
    inputs,
    requests,
    messages,
    replies,
    messageReplies,
  },
};
writeFileSync(new URL("vectors.json", import.meta.url), `${JSON.stringify(vectors, null, 2)}\n`);
