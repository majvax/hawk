import { describe, expect, test } from "bun:test";

import { ALL_DISPLAYS, type Display, displayLabel, parseDisplays, placeDisplays } from "./displays.js";

const main: Display = { id: "DISPLAY1", x: 0, y: 0, width: 1920, height: 1080, primary: true };
const side: Display = { id: "DISPLAY2", x: -1080, y: -420, width: 1080, height: 1920, primary: false };

describe("displays", () => {
  test("events are checked", () => {
    expect(parseDisplays({ displays: [main, side], current: "DISPLAY1" })).toEqual({
      displays: [main, side],
      current: "DISPLAY1",
    });
    expect(parseDisplays({ displays: [], current: "DISPLAY1" })).toBeNull();
    expect(parseDisplays({ displays: [main], current: undefined })).toBeNull();
    expect(parseDisplays({ displays: [main, { ...side, width: 0 }], current: "DISPLAY1" })).toBeNull();
    expect(parseDisplays({ displays: [{ ...main, x: "0" }], current: "DISPLAY1" })).toBeNull();
  });

  test("are numbered as Windows does", () => {
    expect(displayLabel("DISPLAY12")).toBe("Display 12");
    expect(displayLabel("Projector")).toBe("Projector");
    expect(displayLabel(ALL_DISPLAYS)).toBe("All displays");
  });

  test("are drawn to scale, a screen left of the primary one included", () => {
    const { aspect, placed } = placeDisplays([main, side]);
    expect(aspect).toBe(3000 / 1920);
    expect(placed.map(({ display }) => display.id)).toEqual(["DISPLAY2", "DISPLAY1"]);
    expect(placed[0]).toEqual({ display: side, left: 0, top: 0, width: 36, height: 100 });
    expect(placed[1]).toEqual({ display: main, left: 36, top: 21.875, width: 64, height: 56.25 });
  });
});
