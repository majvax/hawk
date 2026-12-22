# `dev` role: a shell, and nothing else

*Status: built.*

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
  opened). Resizes travel as their own message. Each viewer can have 2
  shells and the machine 4. In the dashboard they're tabs in the Terminal
  tab, which can go full screen with keyboard lock, so Ctrl+W, Alt+Tab and
  Esc reach the shell (holding Esc leaves).
* **Privilege.** This is the sharpest edge in the whole system, so the shell
  is **not** SYSTEM. It runs as the interactive user, with that user's
  environment and home directory, and the service refuses to open one
  when nobody is logged on or the token is LocalSystem. Every shell runs
  in a job object that kills everything it started once the shell closes:
  the tab closing, the viewer leaving, or the connection dropping.
* **Flow control.** At most 256 KB of output is unacknowledged per shell,
  and the dashboard only acknowledges what the terminal has drawn, so a
  command printing without end can't flood the relay or the viewer.
* **Machine-side opt-in.** Off unless the machine's config turns it on, and
  the config is set on the machine, never through the relay:

  ```toml
  [[shell]]
  enabled = true
  command = "powershell.exe -NoLogo"   # pwsh.exe, cmd.exe, ...
  ```

* **Accountable.** Every shell is logged with who opened it, as which user,
  for how long and how many bytes each way. Keystrokes are never logged.

Opening a shell is an MFA step-up action: the view has to be elevated
with a fresh code first. Not yet: running shells as a dedicated
low-privilege account instead of the logged-on user, and recording
sessions for the owner to read back.
