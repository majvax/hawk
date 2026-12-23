// The machine's screens, as it lists them, and how to draw them to scale.
// The machine names each one ("DISPLAY1") and says which it's sending;
// everyone watching shares that one. Nothing here touches the DOM.

export interface Display {
  id: string;
  // On the machine's desktop, in pixels: other screens can be left of or
  // above the primary one, so x and y can be negative.
  x: number;
  y: number;
  width: number;
  height: number;
  primary: boolean;
}

// What the machine calls all of its screens in one picture.
export const ALL_DISPLAYS = "all";

export interface Displays {
  displays: Display[];
  // One of their ids, or ALL_DISPLAYS.
  current: string;
}

function parseDisplay(value: unknown): Display | null {
  if (typeof value !== "object" || value === null) return null;
  const { id, x, y, width, height, primary } = value as Record<string, unknown>;
  const whole = [x, y, width, height].every((part) => Number.isInteger(part));
  if (typeof id !== "string" || !whole || (width as number) <= 0 || (height as number) <= 0) return null;
  return { id, x: x as number, y: y as number, width: width as number, height: height as number, primary: primary === true };
}

// A displays event's fields, or null for anything that doesn't make sense.
export function parseDisplays(event: { displays: unknown; current: unknown }): Displays | null {
  if (!Array.isArray(event.displays) || typeof event.current !== "string") return null;
  const displays = event.displays.map(parseDisplay);
  if (displays.length === 0 || displays.some((display) => display === null)) return null;
  return { displays: displays as Display[], current: event.current };
}

// "Display 2" for DISPLAY2, as Windows' own settings number them.
export function displayLabel(id: string): string {
  if (id === ALL_DISPLAYS) return "All displays";
  const number = /^DISPLAY(\d+)$/.exec(id)?.[1];
  return number === undefined ? id : `Display ${number}`;
}

export interface Placed {
  display: Display;
  // Percentages of the box that holds the whole desktop.
  left: number;
  top: number;
  width: number;
  height: number;
}

// Every screen's place in a box with the desktop's own shape (`aspect`,
// width over height), left to right.
export function placeDisplays(displays: Display[]): { aspect: number; placed: Placed[] } {
  const left = Math.min(...displays.map((display) => display.x));
  const top = Math.min(...displays.map((display) => display.y));
  const width = Math.max(...displays.map((display) => display.x + display.width)) - left;
  const height = Math.max(...displays.map((display) => display.y + display.height)) - top;
  const placed = displays
    .map((display) => ({
      display,
      left: ((display.x - left) / width) * 100,
      top: ((display.y - top) / height) * 100,
      width: (display.width / width) * 100,
      height: (display.height / height) * 100,
    }))
    .sort((a, b) => a.left - b.left || a.top - b.top);
  return { aspect: width / height, placed };
}
