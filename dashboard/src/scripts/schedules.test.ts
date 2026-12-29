import { expect, test } from "bun:test";

import { EVERY_NIGHT, describeWhen, newScheduleId, parseSchedule, termsOf } from "./schedules.js";

test("when it runs, in words", () => {
  const said = (when: object) => describeWhen({ ...EVERY_NIGHT, ...when });
  expect(said({})).toBe("Every day at 03:00");
  expect(said({ days: [5, 1, 2, 3, 4], minute: 5 })).toBe("Monday to Friday at 03:05");
  expect(said({ days: [7, 3] })).toBe("Wed, Sun at 03:00");
  expect(said({ every: "hours", hours: 1, minute: 30 })).toBe("Every hour, at :30");
  expect(said({ every: "hours", hours: 6 })).toBe("Every 6 hours, from 00:00");
  expect(said({ every: "month", day: 1 })).toBe("On day 1 of the month at 03:00");
  expect(said({ every: "month", day: 31 })).toBe("On day 31 of the month, or its last, at 03:00");
});

test("what a machine says of one", () => {
  const raw = { id: "a", name: "Backup", language: "shell", minutes: 5, when: { every: "days", days: [1], hour: 4 }, next: 9 };
  const schedule = parseSchedule({ ...raw, latest: { id: "a-1", state: "done", code: 0, schedule: "a" } });
  expect(schedule).toMatchObject({ account: "user", catchUp: false, paused: false, next: 9, latest: { code: 0, schedule: "a" } });
  expect(parseSchedule({ ...raw, when: { every: "blue moon" } })).toBeNull();
  expect(parseSchedule("no")).toBeNull();
  // The same but for when it's next, and not once it's paused.
  const terms = (more: object) => termsOf(parseSchedule({ ...raw, ...more })!);
  expect(terms({ next: 10 })).toBe(terms({}));
  expect(terms({ paused: true })).not.toBe(terms({}));
  expect(newScheduleId()).toMatch(/^[0-9a-f]{20}$/);
});
