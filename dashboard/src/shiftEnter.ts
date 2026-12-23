import type { Terminal } from "@xterm/xterm";

// Shift+Enter, down and up, as the Windows console wants a key it's told
// about in full: ESC [ key ; scan code ; character ; down ; modifiers ;
// repeat _. The character is a line feed, as with Ctrl+Enter: PowerShell and
// others that read keys see Shift+Enter, and Claude Code and others that
// read text see a new line instead of the Enter that sends.
export const SHIFT_ENTER = "\x1b[13;28;10;1;16;1_\x1b[13;28;10;0;16;1_";

// The mode a console sets to say it understands those.
const WIN32_INPUT_MODE = 9001;

type Key = Pick<KeyboardEvent, "key" | "shiftKey" | "ctrlKey" | "altKey" | "metaKey" | "isComposing">;

export function isShiftEnter(event: Key): boolean {
  return (
    event.key === "Enter" && event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey && !event.isComposing
  );
}

// xterm.js sends Shift+Enter as plain Enter, so programs can't tell. A
// console too old for the full key keeps getting that.
export function sendShiftEnter(terminal: Terminal): void {
  let understood = false;
  const follow = (on: boolean) => (params: (number | number[])[]): boolean => {
    if (params.includes(WIN32_INPUT_MODE)) understood = on;
    return false; // xterm.js still handles the others
  };
  terminal.parser.registerCsiHandler({ prefix: "?", final: "h" }, follow(true));
  terminal.parser.registerCsiHandler({ prefix: "?", final: "l" }, follow(false));
  terminal.attachCustomKeyEventHandler((event) => {
    if (!understood || !isShiftEnter(event)) return true;
    if (event.type === "keydown") {
      event.preventDefault(); // or the browser types a line break as well
      terminal.input(SHIFT_ENTER);
    }
    return false;
  });
}
