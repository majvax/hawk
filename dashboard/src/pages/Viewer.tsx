// An open machine: one thin bar, and the screen under it with the input that
// goes back. What's beside the screen, and its part of the bar, are given.
import { type CSSProperties, type DragEvent, type JSX, type ReactNode, type RefObject, useCallback, useEffect, useRef, useState } from "react";

import { useRemoteInput } from "../input/useRemoteInput.js";
import type { Modifier } from "../input/touchKeyboard.js";
import { useTouchInput, useTouchKeyboard } from "../input/useTouchInput.js";
import { POWER, type Permission } from "../permissions.js";
import { MAX_CLIPBOARD_BYTES, MAX_CLIPBOARD_IMAGE_BYTES, type Machine, type PowerAction } from "../protocol.js";
import { UNTRUSTED } from "../security/e2e.js";
import { useStepUp } from "../security/stepUp.js";
import { ALL_DISPLAYS, type Displays, displayLabel, placeDisplays } from "../stream/displays.js";
import { QUALITY_PRESETS, describeQuality } from "../stream/quality.js";
import { canReadImages, canWriteImages, formatBytes, imageProblem } from "../transfer/clipboardImages.js";
import { droppedItems } from "../transfer/folders.js";
import { CopyButton, Corners, Dot, Tag } from "../ui.js";
import type { Dashboard, ViewSecurity } from "../useDashboard.js";
import { ANSWER_TIMEOUT_MS } from "./Connection.js";
import { formatBitrate } from "./machineText.js";
import { POWER_ITEMS } from "./Power.js";

// Chromium only: elsewhere system shortcuts just stay with the browser.
interface KeyboardLock {
  lock?: () => Promise<void>;
  unlock?: () => void;
}
const keyboardLock = (): KeyboardLock | undefined => (navigator as Navigator & { keyboard?: KeyboardLock }).keyboard;

// What the clipboard panel under the screen shows, if anything: text to
// paste typed by hand (when the browser won't hand its clipboard over),
// or the machine's text or picture (when the browser won't take it). A
// picture's object URL is revoked once the panel moves on.
type ClipboardPanel =
  | { kind: "paste"; text: string }
  | { kind: "received"; text: string }
  | { kind: "image"; url: string; width: number; height: number }
  | null;

function byteSize(text: string): number {
  return new TextEncoder().encode(text).length;
}

const formatSize = formatBytes;

// How fingers drive the machine: as a laptop's touchpad (the default on a
// phone, where targets are too small to hit with a finger), or where they
// touch (the default on a tablet). Remembered in this browser.
type TouchControl = "trackpad" | "direct";
const TOUCH_KEY = "hawk.view.touch";

function coarsePointer(): boolean {
  try {
    return window.matchMedia("(pointer: coarse)").matches;
  } catch {
    return false;
  }
}

function loadTouchControl(): TouchControl {
  try {
    const stored = window.localStorage.getItem(TOUCH_KEY);
    if (stored === "trackpad" || stored === "direct") return stored;
  } catch {
    // Storage blocked: the default it is.
  }
  return Math.min(window.screen.width, window.screen.height) < 600 ? "trackpad" : "direct";
}

function saveTouchControl(control: TouchControl): void {
  try {
    window.localStorage.setItem(TOUCH_KEY, control);
  } catch {
    // Not remembered, then.
  }
}

// The extra keys under the screen, for what a phone's keyboard lacks.
const EXTRA_KEYS: { label: string; code: string; modifier?: Modifier }[] = [
  { label: "Esc", code: "Escape" },
  { label: "Tab", code: "Tab" },
  { label: "Ctrl", code: "ControlLeft", modifier: "ControlLeft" },
  { label: "Alt", code: "AltLeft", modifier: "AltLeft" },
  { label: "Shift", code: "ShiftLeft", modifier: "ShiftLeft" },
  { label: "Win", code: "MetaLeft", modifier: "MetaLeft" },
  { label: "←", code: "ArrowLeft" },
  { label: "↑", code: "ArrowUp" },
  { label: "↓", code: "ArrowDown" },
  { label: "→", code: "ArrowRight" },
];

// Keeps a button from taking the focus as it's tapped, so the phone's
// keyboard stays up while the extra keys are used.
function keepFocus(event: { preventDefault: () => void }): void {
  event.preventDefault();
}

export function Viewer({
  dashboard,
  open,
  shown,
  viewing,
  back,
  parts,
  side,
  hasSide,
  onEnd,
}: {
  dashboard: Dashboard;
  open: boolean;
  shown: boolean; // the screen is
  viewing: Machine | null;
  back: ReactNode; // the bar starts with it
  parts: ReactNode; // what can be shown, in the bar
  side: ReactNode; // beside the screen, or in its place
  hasSide: boolean; // it shows
  onEnd: () => void;
}): JSX.Element {
  const {
    status,
    reconnectNow,
    canvasRef,
    picture,
    stats,
    decodeError,
    security,
    clipboard,
    files,
    fileActions,
    sendInput,
    sendClipboard,
    pasteImage,
    sendPower,
    elevated,
    sound,
    setMuted,
    unlockSound,
    sync,
    setSync,
    audioDevices,
    requestAudioDevices,
    selectAudioDevice,
    statsShown,
    setStatsShown,
    setStatsVisible,
    streamQuality,
    setQuality,
    displays,
    selectDisplay,
    sendSas,
    sasResult,
    clearSasResult,
  } = dashboard;
  const requestStepUp = useStepUp();
  const { width, separator, bodyRef } = useSplit();
  const [fullscreen, setFullscreen] = useState(false);
  const [keysLocked, setKeysLocked] = useState(false);
  const [clipPanel, setClipPanel] = useState<ClipboardPanel>(null);
  const [clipNote, setClipNote] = useState<string | null>(null);
  const [dropping, setDropping] = useState(false);
  const dragRef = useRef<{ x: number; y: number }>();
  const [dropNote, setDropNote] = useState<string | null>(null);
  // The one menu behind "More", for everything past the bar's few buttons.
  const [moreMenu, setMoreMenu] = useState(false);
  // The power action waiting for its second click.
  const [armed, setArmed] = useState<PowerAction | null>(null);
  const [powerNote, setPowerNote] = useState<string | null>(null);
  const [sasNote, setSasNote] = useState<string | null>(null);
  const [visitNote, setVisitNote] = useState<string | null>(null);
  // How to use what's just come up, each said once.
  const [hint, setHint] = useState<Hint | null>(null);
  const hintedRef = useRef(new Set<Hint>());
  // When the Ctrl+Alt+Del waiting for its answer was sent; 0 for none.
  const [sasWaiting, setSasWaiting] = useState(0);

  const onScreen = open && shown && viewing !== null;
  // The machine answers, with its screen shown or not.
  const linked = open && viewing !== null && viewing.online && status === "open" && security?.kind === "secured";
  // What the machine said this view may do. It checks again each time: this
  // only decides which buttons make sense to show.
  const can = (permission: Permission): boolean =>
    security?.kind === "secured" && security.permissions.has(permission);
  // Nothing to send input to unless a picture is actually up.
  const canControl =
    onScreen &&
    viewing.online &&
    status === "open" &&
    picture !== null &&
    can("screen.control") &&
    elevated;
  // Could control it, once a fresh second factor is proved.
  const controlLocked =
    onScreen &&
    viewing.online &&
    status === "open" &&
    can("screen.control") &&
    !elevated;
  const secured = onScreen && linked;
  const canReadClipboard = secured && clipboard.access !== "off" && can("clipboard.read");
  const canPaste = secured && clipboard.access !== "off" && can("clipboard.paste");
  // Lock, sign out, restart, shut down: elevated, on a machine that does them.
  const canPower = linked && viewing.power === true && POWER_ITEMS.some(({ action }) => can(POWER[action])) && elevated;
  // The machine's output devices: choosing one takes a fresh factor, and
  // restarts the stream for a moment.
  const listsDevices = secured && viewing.audioDevices === true && can("screen.sound");
  const canChooseDevice = listsDevices && elevated;
  // Whether it sends its sound is asked for too, and again each time its
  // stream starts over (it then says its displays): that may be why.
  useEffect(() => {
    if (listsDevices) requestAudioDevices();
  }, [listsDevices, requestAudioDevices, displays]);
  // One that has no sound to send, such as a Linux machine, lists none.
  const silent = secured && can("screen.sound") && (!listsDevices || audioDevices?.sound === false);
  const defaultName = audioDevices?.devices.find((device) => device.default)?.name;
  // The stream's quality preset: whoever controls it picks it for everyone
  // watching. No fresh factor: it only changes how the picture is encoded.
  const canChooseQuality = secured && viewing.quality === true && can("screen.control");
  // Which screen everyone watching sees: control picks, when there's more
  // than one to pick from.
  const canChooseDisplay =
    secured && viewing.displays === true && can("screen.control") && (displays?.displays.length ?? 0) > 1;
  // Ctrl+Alt+Del: elevated, as with input (it's a key press).
  const canSas = secured && viewing.sas === true && can("screen.sas") && elevated;

  const canSendFiles = secured && files.enabled && can("files.send@user") && elevated;
  // Without control, there may still be something here that takes a fresh code.
  const othersLocked =
    secured &&
    !can("screen.control") &&
    !elevated &&
    ((viewing.power === true && POWER_ITEMS.some(({ action }) => can(POWER[action]))) ||
      (viewing.sas === true && can("screen.sas")) ||
      (files.enabled && can("files.send@user")) ||
      listsDevices);
  // Dropping files on the screen sends them: to where they're let go, if the
  // machine and this account's access allow it, or else to its drop folder. The Files
  // tab follows them. The screen is the signed-in user's, and so are they.
  const placeOf = (event: DragEvent): { x: number; y: number } | undefined => {
    const picture = canvasRef.current?.getBoundingClientRect();
    if (!files.places || !can("files.drop") || !onScreen || picture === undefined) return undefined;
    const x = (event.clientX - picture.left) / Math.max(1, picture.width);
    const y = (event.clientY - picture.top) / Math.max(1, picture.height);
    return x >= 0 && x <= 1 && y >= 0 && y <= 1 ? { x, y } : undefined;
  };
  const onDragOver = (event: DragEvent): void => {
    if (!canSendFiles || !event.dataTransfer.types.includes("Files")) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "copy";
    setDropping(true);
    // The machine's own pointer shows what they'd be dropped on. This comes
    // every few hundredths of a second, moved or not.
    const place = placeOf(event);
    if (place !== undefined && (place.x !== dragRef.current?.x || place.y !== dragRef.current.y)) {
      sendInput({ kind: "mouse_move", ...place });
    }
    dragRef.current = place;
  };
  const onDrop = (event: DragEvent): void => {
    setDropping(false);
    if (!canSendFiles) return;
    event.preventDefault();
    const dropped = droppedItems(event.dataTransfer);
    if (dropped.length === 0) return;
    const place = placeOf(event);
    fileActions.upload(dropped, { place, account: "user" });
    const what = dropped.length === 1 ? (dropped[0]?.name ?? "a file") : `${dropped.length} items`;
    setDropNote(place !== undefined ? `Sending ${what} there.` : `Sending ${what} to the drop folder: see Files.`);
  };
  // That they got there can be seen; that they didn't, not.
  const undropped = files.transfers
    .flatMap(({ id, name: file, placed }) =>
      typeof placed === "object" && placed !== null
        ? [{ id, note: `${file} went to the drop folder instead: ${placed.not}.` }]
        : [],
    )
    .pop();
  useEffect(() => {
    if (undropped !== undefined) setDropNote(undropped.note);
  }, [undropped?.id]);

  // A picture shown in the panel is let go of once it's gone from there.
  useEffect(() => {
    if (clipPanel?.kind !== "image") return;
    const url = clipPanel.url;
    return () => URL.revokeObjectURL(url);
  }, [clipPanel]);

  // A new view, or none: whatever the panel held was for the last one.
  useEffect(() => {
    setClipPanel(null);
    setClipNote(null);
    setDropNote(null);
    setMoreMenu(false);
  }, [viewing?.id, canReadClipboard]);

  // A share for one visit is over once they leave.
  const oneVisit = viewing?.singleView === true;
  useEffect(() => {
    if (oneVisit) setVisitNote("This is your one visit: once you disconnect, the machine is no longer shared with you.");
  }, [viewing?.id, oneVisit]);

  // Pings for the round trip only go out while the overlay is on screen.
  useEffect(() => {
    setStatsVisible(onScreen && statsShown);
    return () => setStatsVisible(false);
  }, [onScreen, setStatsVisible, statsShown]);

  useEffect(() => {
    setMoreMenu(false);
    setArmed(null);
    setPowerNote(null);
    setSasNote(null);
    setSasWaiting(0);
  }, [viewing?.id]);

  // A second click has to come soon after the first.
  useEffect(() => {
    if (armed === null) return;
    const timer = window.setTimeout(() => setArmed(null), 4000);
    return () => window.clearTimeout(timer);
  }, [armed]);

  const choosePower = (action: PowerAction): void => {
    const item = POWER_ITEMS.find((candidate) => candidate.action === action);
    if (item === undefined || viewing === null) return;
    if (item.warning !== null && armed !== action) {
      setArmed(action);
      return;
    }
    setArmed(null);
    setMoreMenu(false);
    if (sendPower(action)) setPowerNote(item.sent(viewing.name));
  };

  const pressSas = (): void => {
    if (!sendSas()) return;
    setSasNote("Pressing Ctrl+Alt+Del…");
    setSasWaiting(Date.now());
  };

  // The relay drops a request it won't pass on without a word, and a
  // machine can go away before answering.
  useEffect(() => {
    if (sasWaiting === 0) return;
    const timer = window.setTimeout(() => {
      setSasWaiting(0);
      setSasNote("No answer from the machine.");
    }, ANSWER_TIMEOUT_MS);
    return () => window.clearTimeout(timer);
  }, [sasWaiting]);

  // The machine's answer: pressed, or why not (most often a policy of
  // Windows that the message says how to change).
  useEffect(() => {
    if (sasResult === null) return;
    setSasNote(
      sasResult.sent
        ? "Pressed Ctrl+Alt+Del: the machine shows its sign-in or security screen."
        : `Ctrl+Alt+Del wasn't pressed. ${sasResult.error}`,
    );
    setSasWaiting(0);
    // Shown once: a view opened later doesn't bring it back.
    clearSasResult();
  }, [sasResult, clearSasResult]);

  // Text or a picture from the machine: straight onto this computer's
  // clipboard where the browser allows it, otherwise shown to copy (or
  // save) by hand.
  const latest = clipboard.latest;
  const images = clipboard.images;
  useEffect(() => {
    if (latest === null) return;
    const what = latest.pushed ? "Copied on the machine" : "The machine's clipboard";
    if (latest.kind === "too_large") {
      setClipNote(
        `${latest.pushed ? "A picture copied on the machine" : "The machine's clipboard holds a picture that"} is ` +
          `too large to send (more than ${formatSize(MAX_CLIPBOARD_IMAGE_BYTES)} as PNG, or past 8K).`,
      );
      return;
    }
    if (latest.kind === "image") {
      const blob = new Blob([latest.png], { type: "image/png" });
      const described = `a ${latest.width}×${latest.height} picture, ${formatSize(latest.png.length)}`;
      const show = (why: string): void => {
        setClipPanel({ kind: "image", url: URL.createObjectURL(blob), width: latest.width, height: latest.height });
        setClipNote(`${what}: ${described}; ${why}`);
      };
      if (!document.hasFocus()) {
        show("copy or save it below.");
        return;
      }
      if (!canWriteImages()) {
        show("this browser won't let the page copy pictures, so right-click it below to copy it, or save it.");
        return;
      }
      navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]).then(
        () => {
          setClipPanel((prev) => (prev?.kind === "image" ? null : prev));
          setClipNote(`${what} is on your clipboard: ${described}.`);
        },
        () => show("this browser wouldn't let the page copy it, so copy or save it below."),
      );
      return;
    }
    if (latest.text === "") {
      if (!latest.pushed) setClipNote(images ? "The machine's clipboard has no text or picture." : "The machine's clipboard has no text.");
      return;
    }
    const size = formatSize(byteSize(latest.text));
    if (!document.hasFocus()) {
      setClipPanel({ kind: "received", text: latest.text });
      setClipNote(`${what} (${size}); copy it below.`);
      return;
    }
    navigator.clipboard.writeText(latest.text).then(
      () => {
        setClipPanel((prev) => (prev?.kind === "received" ? null : prev));
        setClipNote(`${what} is on your clipboard (${size}).`);
      },
      () => {
        setClipPanel({ kind: "received", text: latest.text });
        setClipNote(`${what} (${size}); this browser won't let the page copy it, so copy it below.`);
      },
    );
  }, [latest, images]);

  const pasteText = (text: string): void => {
    if (text === "") {
      setClipNote("There's no text to paste.");
      return;
    }
    const size = byteSize(text);
    if (size > MAX_CLIPBOARD_BYTES) {
      setClipNote(`That's ${formatSize(size)}; the most the machine takes is ${formatSize(MAX_CLIPBOARD_BYTES)}.`);
      return;
    }
    if (sendClipboard(text)) {
      setClipPanel(null);
      setClipNote(`Sent ${formatSize(size)} to the machine's clipboard. Paste it there with Ctrl+V.`);
    }
  };

  // A picture to the machine's clipboard, with a note on how it went.
  // Resolves to whether it's there.
  const pastePicture = async (png: Blob): Promise<boolean> => {
    const bytes = new Uint8Array(await png.arrayBuffer());
    const problem = imageProblem(bytes);
    if (problem !== null) {
      setClipNote(`Not pasted: ${problem}.`);
      return false;
    }
    setClipNote(`Sending a picture (${formatSize(bytes.length)}) to the machine's clipboard…`);
    const result = await pasteImage(bytes);
    setClipNote(
      result.ok
        ? `The picture (${formatSize(bytes.length)}) is on the machine's clipboard. Paste it there with Ctrl+V.`
        : `The picture wasn't pasted: ${result.message}.`,
    );
    return result.ok;
  };

  const pasteFromClipboard = async (): Promise<void> => {
    // Text wins over a picture copied with it, as on the machine. Browsers
    // that hand over only text (or nothing) fall through to that.
    if (clipboard.images && canReadImages()) {
      try {
        const items = await navigator.clipboard.read();
        const text = items.find((item) => item.types.includes("text/plain"));
        const picture = items.find((item) => item.types.includes("image/png"));
        if (text !== undefined) {
          pasteText(await (await text.getType("text/plain")).text());
          return;
        }
        if (picture !== undefined) {
          setClipPanel(null);
          await pastePicture(await picture.getType("image/png"));
          return;
        }
        setClipNote("There's no text or picture to paste.");
        return;
      } catch {
        // Refused, or not for pictures here: try for text alone.
      }
    }
    let text: string;
    try {
      text = await navigator.clipboard.readText();
    } catch {
      // Not allowed, or not supported: let it be pasted in by hand.
      setClipPanel({ kind: "paste", text: "" });
      setClipNote(
        clipboard.images
          ? "This browser won't hand the page your clipboard; paste the text below, or press Ctrl+V on the screen to send a picture."
          : "This browser won't hand the page your clipboard; paste the text below.",
      );
      return;
    }
    pasteText(text);
  };

  // Ctrl+V on the screen: this computer's text goes first, quietly; a
  // problem with it still shows below the screen.
  const pasteOnKey = (text: string): boolean => {
    const size = byteSize(text);
    if (size > MAX_CLIPBOARD_BYTES) {
      setClipNote(`Not pasted: ${formatSize(size)} is more than the machine takes (${formatSize(MAX_CLIPBOARD_BYTES)}).`);
      return false;
    }
    return sendClipboard(text);
  };
  const input = useRemoteInput(
    canvasRef,
    canControl,
    sendInput,
    canPaste ? pasteOnKey : null,
    canSas ? pressSas : null,
    canPaste && clipboard.images ? pastePicture : null,
  );

  // Touch: fingers on the screen, a pinch zooming the picture here, and the
  // phone's keyboard. Shown once this looks like a touch device.
  const screenRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<HTMLDivElement>(null);
  const cursorRef = useRef<HTMLDivElement>(null);
  const keyboardRef = useRef<HTMLTextAreaElement>(null);
  const [coarse] = useState(coarsePointer);
  const [touchControl, setTouchControl] = useState(loadTouchControl);
  const watching = onScreen && picture !== null;
  const touch = useTouchInput(
    screenRef,
    viewRef,
    canvasRef,
    cursorRef,
    watching,
    canControl ? touchControl : "view",
    sendInput,
    // A finger on the screen takes control as a click does, unless the
    // keyboard is up: taking the focus from it would put it away.
    () => {
      if (document.activeElement !== keyboardRef.current) canvasRef.current?.focus({ preventScroll: true });
    },
  );
  const touchShown = watching && (coarse || touch.touched);
  const keyboard = useTouchKeyboard(keyboardRef, canControl && touchShown, sendInput, viewing?.text === true);
  const controlling = input.active || keyboard.typing;
  const nextHint: Hint | null = !watching
    ? null
    : touchShown
      ? canControl
        ? touchControl
        : "zoom"
      : !canControl
        ? null
        : input.active
          ? keysLocked
            ? "locked"
            : "keys"
          : "click";
  useEffect(() => {
    if (nextHint === null || hintedRef.current.has(nextHint)) return;
    hintedRef.current.add(nextHint);
    setHint(nextHint);
  }, [nextHint]);
  const chooseTouchControl = (control: TouchControl): void => {
    setTouchControl(control);
    saveTouchControl(control);
  };
  const toggleControl = (): void => {
    if (!controlling) return canvasRef.current?.focus({ preventScroll: true });
    keyboard.close();
    input.release();
  };

  const getClipboard = (): void => {
    if (sendClipboard(null)) setClipNote(null);
  };
  const clipboardMenu = canPaste || canReadClipboard;
  // The menu closes on any click outside it (or its button).
  useEffect(() => {
    if (!moreMenu) return;
    const onPointer = (event: PointerEvent): void => {
      const target = event.target as Element | null;
      if (target?.closest(".session-more") == null) {
        setMoreMenu(false);
        setArmed(null);
      }
    };
    document.addEventListener("pointerdown", onPointer);
    return () => document.removeEventListener("pointerdown", onPointer);
  }, [moreMenu]);

  useEffect(() => {
    const onChange = (): void => {
      const isFull = document.fullscreenElement !== null;
      setFullscreen(isFull);
      if (!isFull) {
        keyboardLock()?.unlock?.();
        setKeysLocked(false);
      }
    };
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, []);

  // Leaving the machine ends it too.
  useEffect(() => {
    if (!open && document.fullscreenElement !== null) void document.exitFullscreen().catch(() => {});
  }, [open]);

  const toggleFullscreen = async (): Promise<void> => {
    if (document.fullscreenElement !== null) {
      await document.exitFullscreen().catch(() => {});
      return;
    }
    try {
      // The page, since the machine fills it: dialogs show over it too.
      await document.documentElement.requestFullscreen();
    } catch {
      return;
    }
    // In fullscreen, Chromium can hand the page the keys it normally keeps
    // (Alt+Tab, Ctrl+W, Esc), so they reach the machine too.
    try {
      await keyboardLock()?.lock?.();
      setKeysLocked(keyboardLock()?.lock !== undefined);
    } catch {
      setKeysLocked(false);
    }
    // Unless it may be the terminal they're typing in.
    if (onScreen && !hasSide) canvasRef.current?.focus();
  };

  const signal = onScreen ? signalFor({ viewing, status, picture, stats, decodeError, security }) : null;
  const name = viewing?.name ?? "";
  const hasMore = onScreen || canPower;
  const soundText = sound.blocked ? "Click for sound" : sound.muted ? "Sound off" : "Sound on";
  const toggleSound = (): void => (sound.blocked ? unlockSound() : setMuted(!sound.muted));
  const hasSound = onScreen && sound.supported && can("screen.sound");

  // Everything past the bar's few buttons.
  const moreItems = (): JSX.Element | null =>
    viewing === null ? null : (
          <div className="stage-menu" role="menu">
            <button
              type="button"
              role="menuitem"
              className="only-narrow"
              onClick={() => {
                setMoreMenu(false);
                void toggleFullscreen();
              }}
            >
              {fullscreen ? "Exit full screen" : "Full screen"}
            </button>
            {hasSound && (
              <button
                type="button"
                role="menuitemcheckbox"
                aria-checked={!silent && !sound.muted && !sound.blocked}
                className="only-narrow"
                disabled={silent}
                onClick={toggleSound}
              >
                {!silent && !sound.muted && !sound.blocked ? "✓ " : ""}
                {silent ? "No sound: this machine doesn't send it" : "Sound"}
              </button>
            )}
            {onScreen && (
              <>
            <div className="stage-menu-label">Stream</div>
            <button
              type="button"
              role="menuitemcheckbox"
              aria-checked={statsShown}
              onClick={() => {
                setMoreMenu(false);
                setStatsShown(!statsShown);
              }}
            >
              {statsShown ? "✓ " : ""}Stats over the picture
              {stats !== null && (
                <span className="stage-menu-hint">
                  {" · "}
                  {picture !== null && `${picture.width}×${picture.height}, `}
                  {formatBitrate(stats.kbps)}
                  {stats.dropped > 0 && `, ${stats.dropped} dropped`}
                </span>
              )}
            </button>
            {sound.supported && !silent && (
              <button
                type="button"
                role="menuitemcheckbox"
                aria-checked={sync}
                title={sync ? "The picture waits for the sound" : "Picture and sound each as soon as they arrive"}
                onClick={() => setSync(!sync)}
              >
                {sync ? "✓ " : ""}Sync to sound
              </button>
            )}
              </>
            )}
            {canChooseDisplay && displays !== null && (
              <>
                <div className="stage-menu-label">Display, for everyone watching</div>
                <DisplayPicker
                  displays={displays}
                  onPick={(id) => {
                    setMoreMenu(false);
                    if (id !== displays.current) selectDisplay(id);
                  }}
                />
              </>
            )}
            {canChooseQuality && (
              <>
                <div className="stage-menu-label">Quality, for everyone watching</div>
                {QUALITY_PRESETS.map((entry) => (
                  <button
                    key={entry.preset}
                    type="button"
                    role="menuitemradio"
                    aria-checked={streamQuality?.preset === entry.preset}
                    title={entry.hint}
                    onClick={() => {
                      setMoreMenu(false);
                      if (streamQuality?.preset !== entry.preset) setQuality(entry.preset);
                    }}
                  >
                    {streamQuality?.preset === entry.preset ? "✓ " : ""}
                    {entry.label}
                    <span className="stage-menu-hint"> · {entry.hint}</span>
                  </button>
                ))}
              </>
            )}
            {listsDevices && (
              <>
                <div className="stage-menu-label">Output device on {viewing.name}</div>
                {audioDevices === null ? (
                  <button type="button" disabled>
                    Asking…
                  </button>
                ) : !audioDevices.sound ? (
                  <button type="button" disabled>
                    This machine doesn't send its sound
                  </button>
                ) : (
                  [{ id: "", name: `Default (${defaultName ?? "none"})` }, ...audioDevices.devices].map((device) => (
                    <button
                      key={device.id === "" ? "default" : device.id}
                      type="button"
                      role="menuitemradio"
                      aria-checked={audioDevices.selected === device.id}
                      disabled={!canChooseDevice}
                      title={canChooseDevice ? undefined : "Confirm it's you first"}
                      onClick={() => {
                        setMoreMenu(false);
                        if (audioDevices.selected !== device.id) selectAudioDevice(device.id);
                      }}
                    >
                      {audioDevices.selected === device.id ? "✓ " : ""}
                      {device.name}
                    </button>
                  ))
                )}
                {audioDevices?.sound === true && !elevated && (
                  <button
                    type="button"
                    onClick={() => void requestStepUp().then((ok) => ok && dashboard.elevate())}
                  >
                    Confirm it's you to choose…
                  </button>
                )}
              </>
            )}
            {clipboardMenu && (
              <>
                <div className="stage-menu-label">
                  Clipboard
                  {canReadClipboard && clipboard.access === "sync" && ": what's copied there comes to yours while this page is in front"}
                </div>
                {canPaste && (
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      setMoreMenu(false);
                      void pasteFromClipboard();
                    }}
                  >
                    Paste my clipboard to the machine
                  </button>
                )}
                {canReadClipboard && (
                  <button
                    type="button"
                    role="menuitem"
                    disabled={clipboard.waiting}
                    onClick={() => {
                      setMoreMenu(false);
                      getClipboard();
                    }}
                  >
                    Copy the machine's clipboard to mine
                  </button>
                )}
              </>
            )}
            {(canSas || canPower) && <div className="stage-menu-label">Power</div>}
            {canSas && (
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setMoreMenu(false);
                  pressSas();
                }}
              >
                Send Ctrl+Alt+Del
                <span className="stage-menu-hint"> · or Ctrl+Alt+End on the screen</span>
              </button>
            )}
            {canPower &&
              POWER_ITEMS.filter(
                ({ action }) =>
                  can(POWER[action]) && ((action !== "sleep" && action !== "hibernate") || viewing[action] === true),
              ).map((item) => (
                <button
                  key={item.action}
                  type="button"
                  role="menuitem"
                  className={armed === item.action ? "armed" : undefined}
                  onClick={() => choosePower(item.action)}
                >
                  {armed === item.action ? `${item.label} ${viewing.name}? ${item.warning} Click again.` : item.label}
                </button>
              ))}
          </div>
    );

  return (
    // Any click lets the browser start the sound.
    <div
      className={["session", controlling && "controlling"].filter(Boolean).join(" ")}
      hidden={!open}
      onPointerDown={unlockSound}
    >
      <div className="session-bar">
        {back}
        {/* How it's doing: it gives way first when the bar runs short. */}
        <div className="session-info">
          {status !== "open" ? (
            <>
              <span className="warn">Link down</span>
              <button type="button" onClick={reconnectNow}>
                Retry now
              </button>
            </>
          ) : (
            onScreen &&
            stats !== null && (
              <span className="session-numbers">
                {stats.fps} fps
                {stats.rttMs !== null && ` · ${Math.round(stats.rttMs)} ms`}
                {stats.debug !== null && ` · ${stats.debug}`}
              </span>
            )
          )}
          {secured && !can("screen.control") && <span title="You can watch this screen but not send it input">View only</span>}
          {oneVisit && (
            <Tag tone="warn">One visit</Tag>
          )}
        </div>
        {(controlLocked || othersLocked) && (
          <button type="button" onClick={() => void requestStepUp().then((ok) => ok && dashboard.elevate())}>
            {controlLocked ? "Take control" : "Confirm it's you"}
          </button>
        )}
        {canControl && (
          <button
            type="button"
            className="session-control"
            aria-pressed={controlling}
            title={
              controlling
                ? "Your mouse and keyboard are on the machine. Press to take them back, or click outside its screen"
                : "Use its mouse and keyboard, or click its screen"
            }
            // Pressed, it would take the keyboard from the screen by itself.
            onMouseDown={keepFocus}
            onClick={toggleControl}
          >
            Control
          </button>
        )}
        {hasSound && (
          <button
            type="button"
            className="only-wide"
            aria-pressed={!silent && !sound.muted && !sound.blocked}
            title={
              silent
                ? "This machine doesn't send its sound"
                : sound.blocked
                  ? "Your browser holds sound back until you click"
                  : undefined
            }
            disabled={silent}
            onClick={toggleSound}
          >
            {silent ? "No sound" : soundText}
          </button>
        )}
        <div className="session-parts" role="group" aria-label="Show">
          {parts}
        </div>
        {hasMore && (
          <div className="session-more">
            <button
              type="button"
              aria-expanded={moreMenu}
              onClick={() => {
                setArmed(null);
                // Fresh each time: devices come and go.
                if (!moreMenu && listsDevices) requestAudioDevices();
                setMoreMenu(!moreMenu);
              }}
            >
              {clipboard.waiting ? "Getting…" : "More ▾"}
            </button>
            {moreMenu && moreItems()}
          </div>
        )}
        <button type="button" className="only-wide" onClick={() => void toggleFullscreen()}>
          {fullscreen ? "Exit full screen" : "Full screen"}
        </button>
        <button type="button" className="session-end" onClick={onEnd}>
          Disconnect
        </button>
      </div>
      <div
        ref={bodyRef}
        className={["session-body", onScreen && hasSide && "both"].filter(Boolean).join(" ")}
        style={{ "--side": width } as CSSProperties}
      >
        <div className={controlling ? "stage controlling" : "stage"} hidden={!shown}>
        <div
          ref={screenRef}
          className={["stage-screen", dropping && "dropping", watching && "touchable", touchShown && "touch"]
            .filter(Boolean)
            .join(" ")}
          onDragOver={onDragOver}
          onDragLeave={() => setDropping(false)}
          onDrop={onDrop}
        >
          <Corners />
          {/* What a pinch zooms: the picture (and the <video> the MSE
              fallback lays under it), not the marks or the overlays. */}
          <div ref={viewRef} className="stage-view">
            <canvas
              ref={canvasRef}
              className={[
                (!onScreen || picture === null) && "hidden",
                canControl && "controllable",
                input.active && "controlling",
              ]
                .filter(Boolean)
                .join(" ")}
              // Focusable only when it can be controlled: focusing it is what
              // starts sending input, and Tab shouldn't land on a dead screen.
              tabIndex={canControl ? 0 : -1}
              aria-label={onScreen ? `${name} screen` : undefined}
            />
          </div>
          <div
            ref={cursorRef}
            className="touch-cursor"
            hidden={!(canControl && touchControl === "trackpad" && touch.touched)}
          >
            <svg viewBox="0 0 12 18" width="12" height="18" aria-hidden="true">
              <path d="M0.5 0.5 L0.5 14.5 L4 11.2 L6.4 16.8 L8.6 15.9 L6.3 10.4 L11 10.4 Z" />
            </svg>
          </div>
          {canControl && touchShown && (
            <textarea
              ref={keyboardRef}
              className="touch-keyboard"
              aria-label={`Type on ${name}`}
              autoCapitalize="off"
              autoComplete="off"
              autoCorrect="off"
              spellCheck={false}
              tabIndex={-1}
            />
          )}
          {onScreen && statsShown && (
            <StatsOverlay stats={stats} picture={picture} pings={viewing.ping === true} quality={streamQuality} />
          )}
          {signal}
        </div>
        {touchShown && (
          <div className="touch-bar" role="toolbar" aria-label="Touch controls">
            {canControl && (
              <>
                <button
                  type="button"
                  aria-pressed={touchControl === "trackpad"}
                  title="Drag to move the pointer, tap to click"
                  onClick={() => chooseTouchControl("trackpad")}
                >
                  Trackpad
                </button>
                <button
                  type="button"
                  aria-pressed={touchControl === "direct"}
                  title="Tap where you want to click"
                  onClick={() => chooseTouchControl("direct")}
                >
                  Touch
                </button>
                <button
                  type="button"
                  aria-pressed={keyboard.open}
                  onMouseDown={keepFocus}
                  onClick={keyboard.toggle}
                >
                  Keyboard
                </button>
              </>
            )}
            {touch.zoomed && (
              <button type="button" title="Or tap twice with two fingers" onClick={touch.resetZoom}>
                Fit
              </button>
            )}
            {canControl &&
              keyboard.open &&
              EXTRA_KEYS.map((key) => (
                <button
                  key={key.code}
                  type="button"
                  className="key"
                  aria-pressed={key.modifier === undefined ? undefined : keyboard.latched.has(key.modifier)}
                  title={
                    key.modifier === undefined ? undefined : `${key.label} for the next key; twice for ${key.label} alone`
                  }
                  onPointerDown={keepFocus}
                  onMouseDown={keepFocus}
                  onClick={() => {
                    if (key.modifier === undefined) keyboard.press(key.code);
                    else keyboard.latch(key.modifier);
                  }}
                >
                  {key.label}
                </button>
              ))}
          </div>
        )}
      </div>
        {hasSide && onScreen && separator}
        {side}
        <div className={touchShown ? "session-notes over-touch" : "session-notes"} role="status">
          {hint !== null && hint === nextHint && (
            <Note key={hint} onDone={() => setHint(null)}>
              {HINTS[hint]}
              {hint === "keys" && canSas && " Ctrl+Alt+End presses Ctrl+Alt+Del on the machine."}
            </Note>
          )}
          {(
            [
              [visitNote, setVisitNote],
              [dropNote, setDropNote],
              [powerNote, setPowerNote],
              [sasNote, setSasNote],
              [clipNote, setClipNote],
            ] as const
          ).map(
            ([note, set], index) =>
              note !== null && (
                // What's said of the panel below stays as long as it does.
                <Note key={`${index} ${note}`} stays={set === setClipNote && clipPanel !== null} onDone={() => set(null)}>
                  {note}
                </Note>
              ),
          )}
          {onScreen && clipPanel !== null && (
            <div className="clip-panel">
          {clipPanel.kind === "paste" ? (
            <>
              <textarea
                className="input"
                value={clipPanel.text}
                onChange={(e) => setClipPanel({ kind: "paste", text: e.target.value })}
                placeholder="Text for the machine's clipboard"
                aria-label="Text for the machine's clipboard"
                rows={3}
                autoFocus
              />
              <div className="clip-actions">
                <button type="button" className="btn btn-sm btn-primary" onClick={() => pasteText(clipPanel.text)}>
                  Send
                </button>
                <button type="button" className="btn btn-sm btn-ghost" onClick={() => setClipPanel(null)}>
                  Cancel
                </button>
              </div>
            </>
          ) : clipPanel.kind === "image" ? (
            <>
              <img
                className="clip-image"
                src={clipPanel.url}
                width={clipPanel.width}
                height={clipPanel.height}
                alt="The picture on the machine's clipboard"
              />
              <div className="clip-actions">
                <a className="btn btn-sm btn-primary" href={clipPanel.url} download="clipboard.png">
                  Save
                </a>
                <button type="button" className="btn btn-sm btn-ghost" onClick={() => setClipPanel(null)}>
                  Dismiss
                </button>
              </div>
            </>
          ) : (
            <>
              <textarea
                className="input"
                value={clipPanel.text}
                readOnly
                rows={3}
                aria-label="The machine's clipboard"
              />
              <div className="clip-actions">
                <CopyButton value={clipPanel.text} small />
                <button type="button" className="btn btn-sm btn-ghost" onClick={() => setClipPanel(null)}>
                  Dismiss
                </button>
              </div>
            </>
          )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

type Hint = "click" | "keys" | "locked" | "zoom" | TouchControl;

const HINTS: Record<Hint, string> = {
  click: "Click the screen to send it your mouse and keyboard.",
  keys:
    "Your pointer stands in for the machine's. Ctrl+W, Alt+Tab and Ctrl+Alt+Del stay on this computer; full screen " +
    "sends most of them too.",
  locked: "System shortcuts go to the machine too. Hold Esc to leave full screen.",
  trackpad:
    "Drag to move the pointer, tap to click, tap with two fingers to right-click, hold then drag to drag, drag two " +
    "fingers to scroll. Pinch to zoom.",
  direct: "Tap to click, drag to drag, hold to right-click, drag two fingers to scroll. Pinch to zoom.",
  zoom: "Pinch to zoom.",
};

// Something said over the picture, for as long as it takes to read.
function Note({
  stays = false,
  onDone,
  children,
}: {
  stays?: boolean;
  onDone: () => void;
  children: ReactNode;
}): JSX.Element {
  const [held, setHeld] = useState(false);
  const textRef = useRef<HTMLSpanElement>(null);
  const doneRef = useRef(onDone);
  doneRef.current = onDone;
  useEffect(() => {
    if (stays || held) return;
    const length = textRef.current?.textContent?.length ?? 0;
    const timer = window.setTimeout(() => doneRef.current(), Math.max(6_000, length * 80));
    return () => window.clearTimeout(timer);
  }, [stays, held]);
  return (
    <div className="session-note" onPointerEnter={() => setHeld(true)} onPointerLeave={() => setHeld(false)}>
      <span ref={textRef}>{children}</span>
      <button type="button" aria-label="Dismiss" onMouseDown={keepFocus} onClick={onDone}>
        ×
      </button>
    </div>
  );
}

const SPLIT_KEY = "hawk.session.side";
const [LEAST, MOST] = [20, 75];

// How much of the width what's beside the screen has, and the line between
// them to drag. Remembered in this browser.
function useSplit(): { width: string; separator: JSX.Element; bodyRef: RefObject<HTMLDivElement> } {
  const bodyRef = useRef<HTMLDivElement>(null);
  const [share, setShare] = useState(() => {
    let kept = 0;
    try {
      kept = Number(window.localStorage.getItem(SPLIT_KEY));
    } catch {
      // As if there were none.
    }
    return kept >= LEAST && kept <= MOST ? kept : 42;
  });
  const set = useCallback((next: number): void => {
    const settled = Math.round(Math.min(MOST, Math.max(LEAST, next)) * 10) / 10;
    setShare(settled);
    try {
      window.localStorage.setItem(SPLIT_KEY, String(settled));
    } catch {
      // Not remembered, then.
    }
  }, []);
  const separator = (
    <div
      className="session-split"
      role="separator"
      aria-orientation="vertical"
      aria-label="Drag to share the width"
      aria-valuenow={Math.round(share)}
      aria-valuemin={LEAST}
      aria-valuemax={MOST}
      tabIndex={0}
      onPointerDown={(event) => event.currentTarget.setPointerCapture(event.pointerId)}
      onPointerMove={(event) => {
        const body = bodyRef.current?.getBoundingClientRect();
        if (body === undefined || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
        set(((body.right - event.clientX) / body.width) * 100);
      }}
      onKeyDown={(event) => {
        const step = { ArrowLeft: 2, ArrowRight: -2 }[event.key];
        if (step === undefined) return;
        event.preventDefault();
        set(share + step);
      }}
    />
  );
  return { width: `${share}%`, separator, bodyRef };
}

const BACKEND_LABEL = { webcodecs: "WebCodecs", mse: "MSE (fallback)" } as const;

// "N/A" for what this decoder can't measure.
function orNa(value: number | null, format: (value: number) => string): string {
  return value === null ? "N/A" : format(value);
}

// The machine's screens, to scale and where they sit, to pick one from.
function DisplayPicker({ displays, onPick }: { displays: Displays; onPick: (id: string) => void }): JSX.Element {
  const { aspect, placed } = placeDisplays(displays.displays);
  return (
    <>
      <div className="display-picker" style={{ aspectRatio: aspect, width: `min(calc(100% - 24px), ${Math.round(140 * aspect)}px)` }}>
        {placed.map(({ display, left, top, width, height }) => (
          <button
            key={display.id}
            type="button"
            role="menuitemradio"
            aria-checked={display.id === displays.current}
            aria-label={displayLabel(display.id)}
            title={`${displayLabel(display.id)}, ${display.width}×${display.height}${display.primary ? ", primary" : ""}`}
            style={{ left: `${left}%`, top: `${top}%`, width: `${width}%`, height: `${height}%` }}
            onClick={() => onPick(display.id)}
          >
            {displayLabel(display.id).replace("Display ", "")}
          </button>
        ))}
      </div>
      <button
        type="button"
        role="menuitemradio"
        aria-checked={displays.current === ALL_DISPLAYS}
        onClick={() => onPick(ALL_DISPLAYS)}
      >
        {displayLabel(ALL_DISPLAYS)}
      </button>
    </>
  );
}

// The stream's numbers over the picture, top left. It takes no clicks, so
// input goes on to the screen under it.
// `pings`: the machine answers pings; an older one has no round trip.
// `quality`: what the machine says it encodes at; an older one doesn't.
function StatsOverlay({
  stats,
  picture,
  pings,
  quality,
}: {
  stats: Dashboard["stats"];
  picture: Dashboard["picture"];
  pings: boolean;
  quality: Dashboard["streamQuality"];
}): JSX.Element {
  const rows: [string, string][] =
    stats === null
      ? [["Stream", "…"]]
      : [
          ["Decoder", stats.backend === null ? "…" : BACKEND_LABEL[stats.backend]],
          ["Picture", picture === null ? "…" : `${picture.width}×${picture.height}`],
          ["Video", formatBitrate(stats.kbps)],
          ["Quality", quality === null ? "N/A" : describeQuality(quality)],
          ["Frames/s", `${stats.received} in · ${orNa(stats.decoded, String)} decoded · ${stats.fps} shown`],
          ["Lost/s", `${stats.dropped} dropped · ${stats.skipped} skipped`],
          ["Waiting", `${stats.pending} decrypting · ${orNa(stats.queue, String)} in decoder`],
          [
            stats.backend === "mse" ? "Behind" : "Decode",
            stats.backend === "mse"
              ? orNa(stats.lagMs, (ms) => `${Math.round(ms)} ms`)
              : orNa(stats.decodeMs, (ms) => `${ms.toFixed(1)} ms`),
          ],
          ["Round trip", !pings ? "N/A" : stats.rttMs === null ? "…" : `${Math.round(stats.rttMs)} ms`],
          ["Sound", stats.audioMs === null ? "none playing" : `${stats.audioMs} ms buffered`],
        ];
  return (
    <dl className="stats-overlay" aria-label="Stream stats">
      {rows.map(([label, value]) => (
        <div key={label}>
          <dt>{label}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}

// What covers the screen when there's no live picture to show, if anything.
function signalFor({
  viewing,
  status,
  picture,
  stats,
  decodeError,
  security,
}: {
  viewing: Machine;
  status: Dashboard["status"];
  picture: Dashboard["picture"];
  stats: Dashboard["stats"];
  decodeError: Dashboard["decodeError"];
  security: ViewSecurity | null;
}): ReactNode {
  const over = picture !== null;
  if (status !== "open") {
    return (
      <Signal label="Link down" over={over} searching>
        Lost the connection to the relay. The view resumes once it's back.
      </Signal>
    );
  }
  if (!viewing.online) {
    return viewing.restarting === true ? (
      <Signal label="Restarting" over={over} searching>
        {viewing.name} is restarting. The view resumes when it's back, at its sign-in screen.
      </Signal>
    ) : (
      <Signal label="Machine offline" over={over} searching>
        {viewing.name} went offline. The view resumes when it reconnects.
      </Signal>
    );
  }
  const problem = securityProblem(security);
  if (problem !== null) return <Signal label={problem.label}>{problem.detail}</Signal>;
  if (security?.kind === "securing" && picture === null) {
    return (
      <Signal label="Securing" searching>
        Exchanging keys with {viewing.name}. The stream is encrypted end to end, so it starts once the machine
        has checked your access.
      </Signal>
    );
  }
  if (decodeError !== null) {
    return <Signal label="Can't decode" over={over}>{decodeError}</Signal>;
  }
  if (picture === null) {
    return (
      <Signal label="Awaiting signal" searching>
        <NoPictureYet key={viewing.id} name={viewing.name} />
      </Signal>
    );
  }
  if (stats !== null && !stats.receiving) {
    return (
      <Signal label="Signal lost" over searching>
        No frames for a few seconds. The machine may be switching desktops.
      </Signal>
    );
  }
  return null;
}

// Past this, something's wrong on the machine, rather than slow.
const PICTURE_TAKES_MS = 10_000;

function NoPictureYet({ name }: { name: string }): ReactNode {
  const [late, setLate] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setLate(true), PICTURE_TAKES_MS);
    return () => clearTimeout(timer);
  }, []);
  return late
    ? `${name} still hasn't sent a picture. Its screen may be off, or can't be captured. Its terminal and files don't need it.`
    : `Waiting for the first picture from ${name}.`;
}

// Why the open view can't go ahead securely, if it can't.
function securityProblem(security: ViewSecurity | null): { label: string; detail: string } | null {
  switch (security?.kind) {
    case "untrusted":
      return { label: "Not verified", detail: UNTRUSTED[security.reason] };
    case "rejected":
      return { label: "Refused", detail: `This view was refused: ${security.reason}.` };
    case "failed":
      return { label: "Insecure answer", detail: `The machine's answer didn't check out (${security.message}).` };
    default:
      return null;
  }
}

function Signal({
  label,
  over = false,
  searching = false,
  children,
}: {
  label: string;
  over?: boolean;
  searching?: boolean;
  children: ReactNode;
}): JSX.Element {
  const className = ["signal", over && "over-frame", searching && "searching"].filter(Boolean).join(" ");
  return (
    <div className={className} role="status">
      <span className="bars" aria-hidden>
        <i />
        <i />
        <i />
      </span>
      <span className="label">{label}</span>
      {children}
    </div>
  );
}
