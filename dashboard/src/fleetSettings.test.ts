import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { FLEET_SETTINGS, inherited, others, profileSaid, reachedBy, saidOf, settingsText, withProfile, withSetting } from "./fleetSettings.js";
import { PROFILES, profileNamed } from "./recommended.js";
import { exportPublicKey, generateSigningKey, sign, toBase64 } from "./security/crypto.js";
import { Fleet, type Settings, createFleet, readSettings, writeSettings } from "./security/fleet.js";

const read = (text: string): Settings => readSettings(text)!;

// Company, with Paris inside: two machines and one.
async function company(settings: { company?: string; paris?: string } = {}): Promise<Fleet> {
  const pair = await generateSigningKey();
  const key = toBase64(await exportPublicKey(pair.publicKey));
  const signed = async (statement: string) => ({ statement, signature: toBase64(await sign(pair.privateKey, statement)) });
  const fleet = await Fleet.start(await signed(createFleet("home", key, "kim@example.com", "Company", 10)));
  const change = async (kind: string, fields: Record<string, string>): Promise<void> =>
    fleet.add(await signed(fleet.next(key, 10, kind, Object.entries(fields))));
  await change("add-fleet", { id: "paris", name: "Paris", parent: "home" });
  for (const [id, into] of [["m1", "home"], ["m2", "home"], ["m3", "paris"]] as const) await change("add-machine", { id, key, into });
  if (settings.company !== undefined) await change("settings", { id: "home", settings: settings.company });
  if (settings.paris !== undefined) await change("settings", { id: "paris", settings: settings.paris });
  return fleet;
}

describe("a fleet's settings", () => {
  test("are ones both agents have, with values they take", () => {
    const linux = readFileSync(new URL("../../agent/linux/src/config.rs", import.meta.url), "utf8");
    const windows = readFileSync(new URL("../../agent/windows/service/config.cpp", import.meta.url), "utf8");
    for (const { key, hint, looser, forGood } of FLEET_SETTINGS.flatMap(({ settings }) => settings)) {
      const entry = windows.split(`.key = "${key}"`)[1]?.split(/Setting\{|\n\};/)[0] ?? "";
      expect(entry, key).toContain(".set =");
      expect(entry.includes("Afar::stricter"), key).toBe(looser !== undefined);
      expect(entry.includes("Afar::onwards"), key).toBe(forGood === true);
      if (hint === "On Windows") continue;
      const named: Record<string, string> = { "remote.loosen": "LOOSEN", "remote.access": "ACCESS", "remote.wait_hours": "WAIT" };
      const one = linux.split(`key: ${named[key] ?? `"${key}"`}`)[1]?.split(/Setting \{|\n\];/)[0] ?? "";
      expect(one.includes("Afar::Stricter"), key).toBe(looser !== undefined);
      expect(one.includes("Afar::Onwards"), key).toBe(forGood === true);
    }
  });

  test("say which let people do more", () => {
    const some = withSetting(withSetting(read("made_later.x=1"), "shell.enabled", "true"), "files.enabled", "false");
    expect(writeSettings(some)).toBe("files.enabled=false,made_later.x=1,+shell.enabled=true");
    expect(others(some)).toEqual(["made_later.x"]);
    expect(writeSettings(withSetting(some, "shell.enabled", null))).toBe("files.enabled=false,made_later.x=1");
  });

  test("reach the machines whose own fleet says nothing", async () => {
    const fleet = await company({ company: "shell.enabled=false", paris: "+shell.enabled=true" });
    expect(reachedBy(fleet, "home", "shell.enabled")).toBe(2);
    expect(reachedBy(fleet, "home", "files.enabled")).toBe(3);
    expect(reachedBy(fleet, "paris", "shell.enabled")).toBe(1);
    expect(inherited(fleet, "paris", "shell.enabled")).toEqual({ value: "false", from: "Company" });
    expect(inherited(fleet, "home", "shell.enabled")).toBeNull();
  });

  test("are said before they're signed", async () => {
    const fleet = await company({ company: "shell.enabled=false" });
    const now = fleet.fleets.get("home")!.settings;
    expect(saidOf(fleet, "home", now, now)).toEqual([]);
    expect(saidOf(fleet, "home", now, read("+shell.enabled=true,stream.quality=low"))).toEqual([
      { text: "Terminals on, for 3 machines.", kind: "looser" },
      { text: "Quality “Low”, for 3 machines.", kind: "" },
    ]);
    // What held them back is gone.
    expect(saidOf(fleet, "home", now, read(""))).toEqual([{ text: "Terminals: each machine's own, for 3 machines.", kind: "looser" }]);
    expect(saidOf(fleet, "paris", read("shell.enabled=false"), read("remote.loosen=machine"))).toEqual([
      { text: "Terminals: what Company says (Off), for 1 machine.", kind: "looser" },
      { text: "Letting people do more “Only at the machine”, for 1 machine.", kind: "for good" },
    ]);
  });

  test("are told in the log", () => {
    expect(settingsText("+shell.enabled=true,stream.quality=low")).toBe("Terminals on, Quality “Low”");
    expect(settingsText("")).toBe("nothing said any more");
  });
});

describe("a fleet's machines are for something", () => {
  const said = (name: string, before = "", relay = {}): string => writeSettings(withProfile(read(before), profileNamed(name)!, relay));

  test("it says what a fleet can, and only what's strict on purpose for good", () => {
    expect(said("recommended")).toBe("clipboard.mode=pull,+displays.shareable=all,files.enabled=false,shell.enabled=false,shell.system=false");
    expect(said("server")).toBe("clipboard.mode=pull,+displays.shareable=all,+files.enabled=true,+shell.enabled=true,+shell.system=true");
    expect(said("family")).toBe(said("recommended").replace("shell.enabled", "remote.access=wait,shell.enabled"));
    // What a relay recommends, but not for good.
    expect(said("personal", "", { "clipboard.mode": "off", "remote.access": "accept" })).toBe(
      "clipboard.mode=off,+displays.shareable=all,+files.enabled=true,+shell.enabled=true,shell.system=false",
    );
  });

  test("the rest stays as it was", () => {
    expect(said("personal", "+shell.system=true,stream.quality=low,future.thing=1")).toBe(
      "clipboard.mode=pull,+displays.shareable=all,+files.enabled=true,future.thing=1,+shell.enabled=true,shell.system=false,stream.quality=low",
    );
  });

  test("and it's known again", () => {
    for (const profile of PROFILES) expect(profileSaid(withProfile(new Map(), profile, {}), {})?.name).toBe(profile.name);
    expect(profileSaid(new Map(), {})).toBeUndefined();
    expect(profileSaid(read("+shell.enabled=true"), {})).toBeUndefined();
  });
});
