// The formats shared with the native client: this dashboard still produces
// and accepts what's in client/tests/vectors.json, which the Rust code
// is tested against too. When a format changes on purpose, make the file
// again (see client/tests/make-vectors.ts).
import { describe, expect, test } from "bun:test";

import vectors from "../../../client/tests/vectors.json";
import { fingerprint, fromBase64, toBase64, unseal, utf8 } from "./crypto.js";
import type { InputEvent } from "../protocol.js";

(globalThis as { window?: unknown }).window ??= globalThis;
const { ViewSession, binding, codeHash, fleetBinding } = await import("./e2e.js");
const { Fleet } = await import("./fleet.js");
const { shareFields, sharesOf } = await import("./lists.js");
const { authKeyFor, storeKeyOf } = await import("./keys.js");
const { openSaved, sealSaved } = await import("../scripts/saved.js");
const { boundTo, openKey } = await import("../scripts/copies.js");
const { openAbout, readMailbox } = await import("../scripts/waiting.js");
type ViewSession = (typeof ViewSession)["prototype"];

const { account, machine, result, saved, share, view, waiting } = vectors;

async function accepted(): Promise<ViewSession> {
  const session = await asking();
  await session.accept(view.answer);
  return session;
}

// One the machine hasn't answered yet.
async function asking(): Promise<ViewSession> {
  const privateKey = await crypto.subtle.importKey(
    "pkcs8",
    fromBase64(view.exchangePrivateKey),
    { name: "ECDH", namedCurve: "P-256" },
    false,
    ["deriveBits"],
  );
  const Session = ViewSession as unknown as new (...args: unknown[]) => ViewSession;
  return new Session(machine.id, fromBase64(machine.publicKey), { privateKey }, view.join);
}

describe("formats shared with the native client", () => {
  test("the password derives the same auth key", async () => {
    const real = globalThis.fetch;
    globalThis.fetch = (async () =>
      Response.json({ kdf: "pbkdf2-sha256", iterations: account.iterations })) as unknown as typeof fetch;
    try {
      const user = { email: account.email } as Parameters<typeof authKeyFor>[0];
      expect(await authKeyFor(user, account.password)).toBe(account.authKey);
    } finally {
      globalThis.fetch = real;
    }
  });

  test("saved scripts open, and only as what they are", async () => {
    const key = await storeKeyOf(fromBase64(saved.privateKey));
    const { name, language, minutes, at } = saved.header;
    const opened = { name, language, minutes, account: "system" as const, script: saved.script, at };
    expect(await openSaved(key, saved.id, saved.sealed)).toEqual(opened);
    expect(await openSaved(key, "a", await sealSaved(key, "a", { ...opened, account: "account:web" }, 5))).toEqual({
      ...opened,
      account: "account:web",
      at: 5,
    });
    await expect(openSaved(key, "another", saved.sealed)).rejects.toThrow();
  });

  test("what was left for a machine is known again, and where to leave it", async () => {
    const machineKey = fromBase64(machine.publicKey);
    const mailbox = await readMailbox(waiting.machine, machineKey, waiting.mailbox);
    expect(mailbox).toEqual({ key: fromBase64(waiting.mailboxKey), scripts: ["shell", "powershell"] });
    expect(await readMailbox("another", machineKey, waiting.mailbox)).toBeNull();
    expect(await readMailbox(waiting.machine, fromBase64(account.publicKey), waiting.mailbox)).toBeNull();

    const storeKey = await storeKeyOf(fromBase64(saved.privateKey));
    const run = await openAbout(storeKey, waiting);
    expect(run).toMatchObject({ id: "run-2", name: waiting.left.name, account: "system", state: "waiting", sent: 1_800_000_000_000 });
    expect(await openAbout(storeKey, { ...waiting, run: "another" })).toBeNull();
  });

  test("results open with the key that came along", async () => {
    const storeKey = await storeKeyOf(fromBase64(saved.privateKey));
    const key = await openKey(storeKey, result.machine, result.handed.sealed);
    const open = async (part: "about" | "output", sealed: string): Promise<string> =>
      new TextDecoder().decode(await unseal(key, fromBase64(sealed), boundTo(result.run, part)));
    expect(JSON.parse(await open("about", result.sealedAbout))).toEqual(result.about);
    expect(await open("output", result.sealedOutput)).toBe(result.output);
    await expect(open("about", result.sealedOutput)).rejects.toThrow();
    await expect(openKey(storeKey, "another", result.handed.sealed)).rejects.toThrow();
  });

  test("fingerprints", async () => {
    expect(await fingerprint(fromBase64(machine.publicKey))).toBe(machine.fingerprint);
  });

  test("a stream key may come while the answer is still being read", async () => {
    const session = await asking();
    const answered = session.accept(view.answer);
    await session.addStreamKey(view.answer.wrappedKey);
    await answered;
    expect(session.permissions).not.toBeNull();
  });

  test("frames open", async () => {
    const session = await accepted();
    expect(session.permissions?.list()).toEqual(["*", "*@*"]);
    for (const frame of view.frames) {
      const opened = await session.openFrame(fromBase64(frame.bytes).buffer);
      expect(opened).toEqual({
        isKeyframe: (frame.flags & 1) !== 0,
        isAudio: (frame.flags & 2) !== 0,
        timestamp: frame.timestamp,
        data: utf8(frame.text),
      });
    }
  });

  test("everything sent is sealed the same", async () => {
    const session = await accepted();
    for (const { json, sealed } of view.inputs) {
      expect(await session.sealInput(JSON.parse(json) as InputEvent)).toBe(sealed);
    }
    const requests = [
      session.sealClipboard("héllo"),
      session.sealClipboard(null),
      session.sealPower("restart"),
      session.sealAudioList(),
      session.sealAudioSelect("{id}"),
      session.sealConfigGet(),
      session.sealConfigSet({ version: "v", changes: { a: 1 } }),
      session.sealQuality("auto"),
      session.sealDisplay("DISPLAY2"),
      session.sealSas(),
      session.sealEndProcess({ pid: 7, started: 8 }),
    ];
    expect(await Promise.all(requests)).toEqual(view.requests.map(({ sealed }) => sealed));
    const [file, shell, metrics, image, put] = view.messages;
    const messages = [
      session.sealFile(file!.op, file!.header, utf8(file!.text)),
      session.sealShell(shell!.op, shell!.header),
      session.sealMetrics(metrics!.op, metrics!.header),
      session.sealClipboardImage(image!.op, image!.header),
      session.sealClipboardImagePut(put!.op, put!.header, utf8(put!.text)),
    ];
    expect(await Promise.all(messages)).toEqual(view.messages.map(({ sealed }) => sealed));
  });

  test("a code binds the same keys", async () => {
    const { code, hash, machineBinding } = vectors.enrollment;
    expect(await codeHash(code.toLowerCase())).toBe(hash);
    expect(await fleetBinding(code, vectors.fleet[0]!)).toBe(vectors.enrollment.fleetBinding);
    expect(toBase64(await binding(code, "hawk-enroll-machine-v1", fromBase64(machine.publicKey)))).toBe(machineBinding);
  });

  test("a share says the same, and is read again", async () => {
    const { fleet, refused } = await Fleet.read(vectors.fleet);
    expect([refused, fleet?.owner, fleet?.number]).toEqual([null, machine.ownerPublicKey, 3]);
    const given = { ...share, permissions: share.permissions.split(",") };
    expect(sharesOf(fleet!, machine.id)).toEqual([given]);
    expect(sharesOf(fleet!, "another")).toEqual([]);
    const last = vectors.fleet[2]!.statement;
    expect(last).toEndWith(shareFields(fleet!, given).map((field) => field.join("=")).join("\n"));
  });

  test("everything received opens", async () => {
    const session = await accepted();
    const [clipboard, sas, ended] = view.replies;
    expect(await session.openClipboard(clipboard!.sealed)).toEqual({ text: "copied", pushed: true });
    expect(await session.openSas(sas!.sealed)).toEqual({ sent: false, error: "no" });
    expect(await session.openEndProcess(ended!.sealed)).toEqual({
      ended: true,
      pid: 7,
      started: 8,
      name: "a.exe",
      error: "",
    });
    const open: Record<string, (sealed: string) => Promise<unknown>> = {
      clipboard_image_reply: (sealed) => session.openClipboardImageReply(sealed),
      file: (sealed) => session.openFile(sealed),
      shell: (sealed) => session.openShell(sealed),
      metrics: (sealed) => session.openMetrics(sealed),
      audio: (sealed) => session.openAudio(sealed),
      config: (sealed) => session.openConfig(sealed),
      clipboard_image: (sealed) => session.openClipboardImage(sealed),
    };
    for (const { kind, sealed, op, header, text } of view.messageReplies) {
      expect(await open[kind]?.(sealed)).toEqual({ op, header, data: utf8(text) });
      expect(await open[kind]?.(sealed)).toBeNull(); // not twice
    }
  });
});
