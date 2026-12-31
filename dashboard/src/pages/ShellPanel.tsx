import "@xterm/xterm/css/xterm.css";

import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import { type JSX, useEffect, useRef, useState } from "react";

import { accountLabel, nameOf, named } from "../accounts.js";
import {
  automaticChoice,
  choiceName,
  describeMinutes,
  loadChoice,
  saveChoice,
  settleChoice,
  type ShellChoice,
  type ShellChoices,
} from "../shell/shellChoices.js";
import type { ShellInfo } from "../shell/shellSessions.js";
import { sendShiftEnter } from "../shell/shiftEnter.js";
import type { ShellActions, ShellsState } from "../useDashboard.js";
import { SignInForm } from "./SignInForm.js";

// Until the terminal has measured itself; it sends its real size at once.
const INITIAL_COLS = 120;
const INITIAL_ROWS = 30;
// How long the first shell waits for the machine to say what it offers. One
// too old to answer opens its own command, as it always did.
const CHOICES_WAIT_MS = 1500;

// Chromium only: in full screen it can hand the page the keys the browser
// keeps for itself (Ctrl+W, Alt+Tab, Esc), so they reach the shell too.
interface KeyboardLock {
  lock?: () => Promise<void>;
  unlock?: () => void;
}
const keyboardLock = (): KeyboardLock | undefined => (navigator as Navigator & { keyboard?: KeyboardLock }).keyboard;

// One shell's terminal. Kept mounted while it isn't shown, so its
// scrollback survives switching tabs.
function TerminalView({ id, actions, shown }: { id: string; actions: ShellActions; shown: boolean }): JSX.Element {
  const hostRef = useRef<HTMLDivElement>(null);
  const terminalRef = useRef<{ terminal: Terminal; fit: () => void } | null>(null);

  useEffect(() => {
    const host = hostRef.current;
    if (host === null) return;
    const terminal = new Terminal({
      fontFamily: '"IBM Plex Mono", "Cascadia Mono", Consolas, monospace',
      fontSize: 13,
      cursorBlink: true,
      scrollback: 5000,
      theme: { background: "#050606" },
    });
    const addon = new FitAddon();
    terminal.loadAddon(addon);
    sendShiftEnter(terminal);
    terminal.open(host);
    // Hidden, the panel has no size. And while a shell's past is written,
    // the terminal keeps the size that was drawn for.
    let restoring = false;
    const fit = (): void => {
      if (!restoring && host.offsetWidth > 0 && host.offsetHeight > 0) addon.fit();
    };
    terminalRef.current = { terminal, fit };

    const typed = terminal.onData((text) => actions.input(id, text));
    const resized = terminal.onResize(({ cols, rows }) => actions.resize(id, cols, rows));
    // Output is acknowledged once xterm has written it, which is what lets
    // the machine send more.
    actions.setSink(id, {
      write: (data, written) => terminal.write(data, written),
      restore: (cols, rows) => {
        restoring = true;
        terminal.reset();
        terminal.resize(cols, rows);
      },
      restored: () => {
        restoring = false;
        fit();
      },
    });
    // Follows the panel's size, full screen included.
    const observer = new ResizeObserver(fit);
    observer.observe(host);

    return () => {
      actions.setSink(id, null);
      observer.disconnect();
      typed.dispose();
      resized.dispose();
      terminal.dispose();
      terminalRef.current = null;
    };
  }, [id, actions]);

  // Shown: fit to the panel and take the keys.
  useEffect(() => {
    const current = terminalRef.current;
    if (!shown || current === null) return;
    current.fit();
    actions.resize(id, current.terminal.cols, current.terminal.rows);
    current.terminal.focus();
  }, [shown, id, actions]);

  return <div ref={hostRef} className="terminal-host" hidden={!shown} />;
}

function tabLabel(shell: ShellInfo): string {
  if (shell.state === "opening") return `${shell.title} (starting)`;
  if (shell.state === "failed") return `${shell.title} (failed)`;
  if (shell.state === "away") return `${shell.title} (reconnecting)`;
  if (shell.state === "elsewhere") return `${shell.title} (elsewhere)`;
  if (shell.state === "exited") return `${shell.title} (ended)`;
  return shell.title;
}

// Which shell the button opens: only what the machine offers.
function ShellMenu({
  choices,
  choice,
  anyAccount,
  signIn,
  onPick,
}: {
  choices: ShellChoices;
  choice: ShellChoice;
  anyAccount: boolean; // they may name one the machine left out
  signIn: JSX.Element | null; // or one they know the password of
  onPick: (choice: ShellChoice) => void;
}): JSX.Element {
  const option = choices.shells.find(({ id }) => id === choice.shell);
  const [other, setOther] = useState("");
  const row = (key: string, label: string, checked: boolean, next: ShellChoice): JSX.Element => (
    <button key={key} type="button" role="menuitemradio" aria-checked={checked} onClick={() => onPick(next)}>
      {checked ? "✓ " : ""}
      {label}
    </button>
  );
  return (
    <div className="stage-menu shell-menu" role="menu">
      <div className="stage-menu-label">Shell</div>
      {choices.shells.map(({ id, name }) => row(id, name, id === choice.shell, { ...choice, shell: id }))}
      <div className="stage-menu-label">Run as</div>
      {option?.accounts.map((account) =>
        row(
          account,
          accountLabel(account, choices.accounts),
          account === choice.account,
          { ...choice, account },
        ),
      )}
      {option !== undefined && nameOf(choice.account) !== null && !option.accounts.includes(choice.account) && (
        row(choice.account, accountLabel(choice.account, choices.accounts), true, choice)
      )}
      {anyAccount && (
        <form
          className="shell-menu-other"
          onSubmit={(event) => {
            event.preventDefault();
            if (other.trim() !== "") onPick({ ...choice, account: named(other.trim()) });
          }}
        >
          <input
            className="input"
            aria-label="Another account"
            placeholder="Another account"
            autoCapitalize="off"
            autoCorrect="off"
            spellCheck={false}
            value={other}
            onChange={(event) => setOther(event.target.value)}
          />
        </form>
      )}
      {signIn !== null && <div className="shell-menu-other">{signIn}</div>}
      {option !== undefined && option.bits.length > 1 && (
        <>
          <div className="stage-menu-label">Architecture</div>
          {option.bits.map((bits) => row(String(bits), `${bits}-bit`, bits === choice.bits, { ...choice, bits }))}
        </>
      )}
      {choice.account === "system" && (
        <div className="stage-menu-label shell-menu-warning">{accountLabel("system", choices.accounts)} has full control of this machine.</div>
      )}
      {choices.keepMinutes > 0 && (
        <div className="stage-menu-label shell-menu-note">
          Shells keep running for {describeMinutes(choices.keepMinutes)} after you leave. Close ends one.
        </div>
      )}
    </div>
  );
}

// Shells on the machine, as tabs of terminals.
export function ShellPanel({
  machineId,
  shells,
  actions,
  connected,
  visible,
  anyAccount,
  withPassword,
}: {
  machineId: string;
  shells: ShellsState;
  actions: ShellActions;
  connected: boolean;
  visible: boolean;
  // They may use any person's account.
  anyAccount: boolean;
  // They may use those they know the password of.
  withPassword: boolean;
}): JSX.Element {
  const panelRef = useRef<HTMLDivElement>(null);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [fullscreen, setFullscreen] = useState(false);
  const [keysLocked, setKeysLocked] = useState(false);
  const list = shells.shells;
  const active = list.find((shell) => shell.id === activeId) ?? list[list.length - 1] ?? null;

  const { choices } = shells;
  const [wanted, setWanted] = useState(() => loadChoice(machineId));
  const [menuOpen, setMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const choice = choices === null ? null : settleChoice(wanted, choices, anyAccount);
  const nothingToOpen = choices !== null && choice === null;

  const openShell = (picked: ShellChoice | null): void => {
    setMenuOpen(false);
    const id = actions.open(INITIAL_COLS, INITIAL_ROWS, picked);
    if (id !== null) setActiveId(id);
  };

  // One they've signed in to opens right away. It's for this visit, so it isn't
  // what the next one starts with.
  const signIn = withPassword ? (
    <SignInForm
      onSignIn={actions.signIn}
      onDone={(account) => {
        const next = { ...(choice ?? { shell: choices?.shells[0]?.id ?? "default", bits: null }), account };
        setWanted(next);
        openShell(next);
      }}
    />
  ) : null;

  useEffect(() => {
    if (visible && connected) actions.requestChoices();
  }, [visible, connected, actions]);

  // The first time it's shown on a live view with nothing in it, a shell
  // starts on its own, once the machine has said what it offers.
  const startedRef = useRef(false);
  const [waited, setWaited] = useState(false);
  useEffect(() => {
    if (startedRef.current || !visible || !connected) return;
    const timer = window.setTimeout(() => setWaited(true), CHOICES_WAIT_MS);
    return () => window.clearTimeout(timer);
  }, [visible, connected]);
  useEffect(() => {
    if (startedRef.current || !visible || !connected || (choices === null && !waited)) return;
    startedRef.current = true;
    if (list.length > 0) return;
    const first = choices === null ? null : automaticChoice(wanted, choices, anyAccount);
    if (choices === null || first !== null) openShell(first);
  }, [visible, connected, choices, waited]);

  useEffect(() => {
    if (!menuOpen) return;
    const onPress = (event: PointerEvent): void => {
      if (!(event.target instanceof Node) || menuRef.current?.contains(event.target) !== true) setMenuOpen(false);
    };
    document.addEventListener("pointerdown", onPress);
    return () => document.removeEventListener("pointerdown", onPress);
  }, [menuOpen]);

  const emptyText = (): string => {
    if (!connected) return "Waiting for the machine…";
    if (nothingToOpen && withPassword) return "Sign in to one of the computer's accounts to open a shell as it.";
    if (nothingToOpen) {
      return choices?.accounts.some(({ id, name }) => id === "user" && name === null) === true
        ? "Nobody is signed in on this machine, so there's no account to open a shell as."
        : "None of the accounts you may use can open a shell on this machine.";
    }
    if (startedRef.current) {
      if (choices === null || choice === null || choice.account === "user") return "No shell is open.";
      if (choices.accounts.some(({ id, name }) => id === "user" && name !== null)) return "No shell is open.";
      const others = choices.accounts.filter(({ id }) => id !== "user").length;
      return others > 1
        ? "Nobody is signed in on this machine. Choose whose account to open a shell as."
        : `Nobody is signed in on this machine. You can open a shell as ${accountLabel(choice.account, choices.accounts)}.`;
    }
    return "Starting a shell…";
  };

  useEffect(() => {
    const onChange = (): void => {
      const isFull = panelRef.current !== null && document.fullscreenElement === panelRef.current;
      setFullscreen(isFull);
      if (!isFull) {
        keyboardLock()?.unlock?.();
        setKeysLocked(false);
      }
    };
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, []);

  // Leaving the tab ends full screen too.
  useEffect(() => {
    if (!visible && document.fullscreenElement === panelRef.current && panelRef.current !== null) {
      void document.exitFullscreen().catch(() => {});
    }
  }, [visible]);

  const toggleFullscreen = async (): Promise<void> => {
    if (document.fullscreenElement !== null) {
      await document.exitFullscreen().catch(() => {});
      return;
    }
    try {
      await panelRef.current?.requestFullscreen();
    } catch {
      return;
    }
    try {
      await keyboardLock()?.lock?.();
      setKeysLocked(keyboardLock()?.lock !== undefined);
    } catch {
      setKeysLocked(false);
    }
  };

  return (
    <div ref={panelRef} className={fullscreen ? "shell-panel fullscreen" : "shell-panel"}>
      <div className="files-head">
        <div className="shell-tabs">
          {list.map((shell) => (
            <button
              key={shell.id}
              type="button"
              className={shell.id === active?.id ? "shell-tab active" : "shell-tab"}
              onClick={() => setActiveId(shell.id)}
            >
              {tabLabel(shell)}
              {shell.account !== "user" && (
                <span className={shell.account === "system" ? "tag tone-warn" : "tag"}>
                  {accountLabel(shell.account, choices?.accounts ?? [])}
                </span>
              )}
            </button>
          ))}
        </div>
        <span className="spacer" />
        {fullscreen && (
          <span className="muted shell-hint">
            {keysLocked ? (
              <>
                Shortcuts go to the shell. Hold <kbd>Esc</kbd> to leave full screen.
              </>
            ) : (
              <>
                <kbd>Esc</kbd> leaves full screen.
              </>
            )}
          </span>
        )}
        <div ref={menuRef} className="shell-new">
          <button
            type="button"
            className="btn btn-sm"
            title={choice !== null && choices !== null ? choiceName(choice, choices) : undefined}
            onClick={() => openShell(choice)}
            disabled={!connected || nothingToOpen}
          >
            {choice === null || choice.account === "user"
              ? "New shell"
              : `New shell as ${accountLabel(choice.account, choices?.accounts ?? [])}`}
          </button>
          {choices !== null && choice !== null && (
            <button
              type="button"
              className="btn btn-sm"
              aria-label="Choose the shell"
              aria-haspopup="menu"
              aria-expanded={menuOpen}
              disabled={!connected}
              onClick={() => {
                // Fresh each time: people sign in and out.
                if (!menuOpen) actions.requestChoices();
                setMenuOpen(!menuOpen);
              }}
            >
              ▾
            </button>
          )}
          {menuOpen && choices !== null && choice !== null && (
            <ShellMenu
              choices={choices}
              choice={choice}
              anyAccount={anyAccount}
              signIn={signIn}
              onPick={(picked) => {
                const settled = settleChoice(picked, choices, anyAccount);
                if (settled === null) return;
                setWanted(settled);
                saveChoice(machineId, settled);
              }}
            />
          )}
        </div>
        {active !== null && (
          <button
            type="button"
            className="btn btn-sm btn-ghost"
            title={active.state === "open" ? "Ends the shell and what it's running" : undefined}
            // Without the machine it would only look closed.
            disabled={active.state === "away" && !connected}
            onClick={() => actions.close(active.id)}
          >
            Close
          </button>
        )}
        <button type="button" className="btn btn-sm btn-ghost" onClick={() => void toggleFullscreen()}>
          {fullscreen ? "Exit full screen" : "Full screen"}
        </button>
      </div>
      {active?.state === "away" && (
        <div className="shell-status">The connection dropped. The shell is still running, and comes back with it.</div>
      )}
      {active?.state === "elsewhere" && (
        <div className="shell-status">
          This shell is open in another tab or on another device.{" "}
          <button type="button" className="btn btn-sm" disabled={!connected} onClick={() => actions.takeOver(active.id)}>
            Continue here
          </button>
        </div>
      )}
      {active !== null && (active.state === "exited" || active.state === "failed") && (
        <div className="shell-status">
          {active.message ?? `The shell exited${active.code !== null ? ` with code ${active.code}` : ""}.`}
        </div>
      )}
      {list.length === 0 && <div className="empty">{emptyText()}</div>}
      {connected && nothingToOpen && signIn}
      {list
        .filter((shell) => shell.state !== "failed")
        .map((shell) => (
          <TerminalView key={shell.id} id={shell.id} actions={actions} shown={visible && shell.id === active?.id} />
        ))}
    </div>
  );
}
