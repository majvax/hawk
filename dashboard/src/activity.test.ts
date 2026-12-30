import { describe, expect, test } from "bun:test";

import {
  type ActivityEvent,
  activityQuery,
  describeDetails,
  eventActor,
  eventCategory,
  eventLabel,
  formatBytes,
  formatDuration,
  kindsFor,
} from "./activity.js";

const event = (overrides: Partial<ActivityEvent>): ActivityEvent => ({
  id: 1,
  at: 0,
  kind: "view_ended",
  userId: 2,
  userEmail: "bob@example.com",
  subjectId: null,
  subjectEmail: null,
  machineId: "m1",
  machineName: "desk",
  through: "share",
  ip: "192.0.2.1",
  userAgent: null,
  details: {},
  ...overrides,
});

describe("activity", () => {
  test("labels and categories", () => {
    expect(eventLabel("shell_used")).toBe("Used a shell");
    expect(eventLabel("something_new")).toBe("something new");
    expect(eventCategory("power")).toBe("actions");
    expect(eventCategory("something_new")).toBe("all");
  });

  test("a sign-in says what was new about it", () => {
    const signIn = (details: ActivityEvent["details"]): string =>
      describeDetails(event({ kind: "sign_in", through: null, details }));
    expect(signIn({})).toBe("");
    expect(signIn({ factor: "totp", newAddress: true })).toBe("with a code · from a new address");
    expect(signIn({ newBrowser: true })).toBe("from a new browser");
    expect(signIn({ newAddress: true, newBrowser: true })).toBe("from a new address and browser");
  });

  test("says who: an account, the relay's terminal, or nobody known", () => {
    expect(eventActor(event({}))).toBe("bob@example.com");
    expect(eventActor(event({ userId: null, userEmail: null, details: { terminal: true } }))).toBe("the relay's terminal");
    expect(eventActor(event({ userId: null, userEmail: null }))).toBeNull();
  });

  test("categories ask for their kinds, everything for none", () => {
    expect(kindsFor("all")).toEqual([]);
    expect(kindsFor("sessions")).toEqual(["view_started", "view_ended", "view_rejected", "view_elevated"]);
    expect(kindsFor("actions")).toContain("ctrl_alt_del");
    expect(kindsFor("actions")).toContain("end_process");
    expect(kindsFor("account")).not.toContain("power");
  });

  test("the query carries only what's set", () => {
    expect(activityQuery({})).toBe("");
    expect(activityQuery({ machine: "a b", before: 40, limit: 50 })).toBe("?machine=a+b&before=40&limit=50");
    expect(activityQuery({ category: "machines", since: 10.7, user: 3 })).toBe(
      "?user=3&kind=machine_enrolled%2Cmachine_renamed%2Cmachine_removed%2Cmachine_moved%2Cenrollment_key_made%2Cenrollment_key_stopped%2Cfleet_created%2Cfleet_renamed%2Cfleet_settings_changed%2Cown_permissions_changed%2Cfleet_offered%2Coffer_ended%2Cfleet_taken_over%2Cfleet_removed%2Cgroup_created%2Cgroup_changed%2Cgroup_removed%2Cgroup_joined%2Cgroup_left%2Cchange_proposed%2Cchange_agreed%2Cproposal_dropped%2Csecond_person_changed%2Cshare_granted%2Cshare_revoked&since=10",
    );
  });

  test("bytes and durations", () => {
    expect(formatBytes(340)).toBe("340 B");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(50 * 1024 * 1024)).toBe("50 MB");
    expect(formatDuration(8)).toBe("8s");
    expect(formatDuration(192)).toBe("3m 12s");
    expect(formatDuration(3840)).toBe("1h 04m");
  });

  test("details in a few words", () => {
    expect(describeDetails(event({ details: { seconds: 192, filesDown: 2048 } }))).toBe("3m 12s · files ↓ 2.0 KB");
    expect(
      describeDetails(
        event({ kind: "share_granted", userId: 1, subjectId: 2, subjectEmail: "bob@example.com", through: "owner", details: { permissions: "screen.watch,screen.sound,clipboard.read", singleView: true } }),
      ),
    ).toBe("bob@example.com · as the owner · View only · one visit");
    expect(describeDetails(event({ kind: "sign_in_failed", through: null, details: { reason: "wrong password" } }))).toBe(
      "wrong password",
    );
    expect(describeDetails(event({ kind: "machine_renamed", through: null, details: { name: "Study" } }))).toBe('to "Study"');
    expect(describeDetails(event({ kind: "mfa_added", through: null, details: { factor: "passkey", name: "YubiKey" } }))).toBe(
      'passkey · "YubiKey"',
    );
    expect(describeDetails(event({ kind: "step_up", through: null, details: { factor: "passkey" } }))).toBe("with a passkey");
    expect(describeDetails(event({ kind: "sign_in", through: null, details: { recoveryCode: true } }))).toBe(
      "with a recovery code",
    );
    expect(describeDetails(event({ kind: "sign_in", through: null, details: { trustedDevice: true } }))).toBe(
      "on a trusted browser",
    );
    const setting = { name: "Keeping: Activity", value: "365 days" };
    expect(describeDetails(event({ kind: "relay_setting_changed", through: null, details: setting }))).toBe(
      '"Keeping: Activity" · 365 days',
    );
  });
});
