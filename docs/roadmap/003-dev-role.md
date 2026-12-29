# `dev` role: a shell, and nothing else

*Status: built, and since replaced: a share now has [permissions](024-fleets-and-permissions.md) instead of a role, with* Terminal only *as a ready-made set.*

A third share role beside **view** and **control**. It grants a terminal on
the machine (and file transfer, where the machine allows it) and no video
stream at all: a few kilobytes a second instead of a few megabits. That
makes a machine usable over tethered data, hotel Wi-Fi or a train. For
anything that isn't inherently graphical it's also simply faster. The owner
gets shells too; control shares don't.

Roles are capabilities, not a ladder:

| | screen | input, clipboard | files | shell |
|---|---|---|---|---|
| view | ✓ | read, if `view_pull` | | |
| control | ✓ | ✓ | ✓ | |
| dev | | | ✓ | ✓ |
| owner | ✓ | ✓ | ✓ | ✓ |

The machine enforces this itself, and the relay checks the same table. A
dev viewer is never given the stream key, so frames are unreadable to it
whatever the relay forwards, and capture doesn't even start for it.

* **How:** a ConPTY (`CreatePseudoConsole`) running the configured command,
  with bytes going both ways over the viewer's end-to-end encrypted channel
  and `xterm.js` in the dashboard (loaded only when a terminal is first
  opened). Resizes travel as their own message. Each account can have
  4 shells and the machine 8. In the dashboard they're tabs in the Terminal
  tab, which can go full screen with keyboard lock, so Ctrl+W, Alt+Tab and
  Esc reach the shell (holding Esc leaves).
* **Privilege.** This is the sharpest edge in the whole system, so the shell
  is **not** SYSTEM by default. It runs as the interactive user, with that user's
  environment and home directory, and the service refuses to open one
  when nobody is logged on or that user's token is LocalSystem. Every shell runs
  in a job object that kills everything it started once the shell closes:
  when it's closed, or its time without a viewer runs out (see below).
* **SYSTEM, for the owner.** `shell.system`, off and locked by default,
  lets the owner role alone choose SYSTEM, for a PC with nobody signed in or
  a broken profile. A dev share can't: existing shares would have become
  full admin access. It runs in the service's own session, on no one's
  desktop, and only as an installed shell found by full path in System32,
  SysWOW64 or Program Files, never as the configured command.
* **Choosing.** The dashboard asks what's available (`list`) and is told
  only what would work for that viewer right then; `open` names a shell, an
  account and 64 or 32 bits from it, never a command line. It asks once the
  terminal is shown, since the relay logs the first message as a shell
  being used. Either side being older falls back to the configured command.
* **Outliving the connection.** A shell belongs to an account's identity key,
  not to a viewer, and lives outside the relay connection, so a lost network,
  a closed tab or a relay restarting leaves it running for `keep_minutes`.
  The machine keeps the last 192 KB of output, cut where a terminal can
  start reading, with the terminal modes set before that. Attaching replays
  it at the size it was drawn for, then the terminal takes its own size,
  which has full-screen programs redraw. One viewer at a time: attaching
  takes it from the last. A revoked or expired share's shells end while
  their viewer is away too. A dashboard that can't come back doesn't send
  `keep`, and its shells end with it as before.
* **Flow control.** At most 256 KB of output is unacknowledged per shell,
  and the dashboard only acknowledges what the terminal has drawn, so a
  command printing without end can't flood the relay or the viewer.
* **Machine-side opt-in.** Off unless the machine's config turns it on, and
  the config is set on the machine, never through the relay:

  ```toml
  [[shell]]
  enabled = true
  command = "powershell.exe -NoLogo"   # pwsh.exe, cmd.exe, ...
  system = false                       # the owner may choose SYSTEM
  ```

* **Accountable.** Every shell is logged with who opened it, as which user,
  for how long and how many bytes each way. Keystrokes are never logged.

Opening a shell is an MFA step-up action: the view has to be elevated
with a fresh code first. Not yet: running shells as a dedicated
low-privilege account instead of the logged-on user, and recording
sessions for the owner to read back.
