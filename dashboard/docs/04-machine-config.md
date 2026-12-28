# Machine config file

Some things are decided by the machine itself, never by the relay:
whether its clipboard can be read, whether files can be sent to it, and
whether it gives out shells. They're set in a file on the machine:

```
C:\ProgramData\HawkAgent\config.toml
```

The agent reads it **when it starts**. After editing it, restart its
service, from an elevated PowerShell:

```powershell
Restart-Service HawkAgent
```

The owner can also change it from the dashboard, in the machine's
**Config** tab (see [below](/docs/machine-config#from-the-dashboard)).

With no file, every feature has its defaults: sound **on**, clipboard
**pull**, file transfer **off**, shells **off**.

**A mistake never opens up more than the defaults.** A file that doesn't
parse, an unknown value, or the same table written twice turns that
feature **off**, and the log says why
(`C:\ProgramData\HawkAgent\hawk-agent.log`, lines starting `config:`).

## On Linux

A [Linux machine](/docs/machine#linux-machines) has the same file, with the
same rules, in `/etc/hawk-agent/config.toml`. `hawk-agent` reads it when it
starts:

```sh
sudo systemctl restart hawk-agent
```

It has the tables for what it can do so far: `[[stream]]`, `[[displays]]`,
`[[files]]`, `[[shell]]`, `[[scripts]]`, `[[metrics]]`, `[[relay]]` and
`[[locked]]`. What differs:

- **A table or a setting it doesn't have is a mistake**, `[[clipboard]]`
  included. An unknown table also locks every setting.
- **`files.drop_dir`** starts with `/`, or with `~/` for the user's home. Empty, it's
  `Hawk` in their downloads.
- **`shell.command`** is empty for your login shell. Anything else is a command
  line that shell runs, such as `tmux new -A -s hawk`.
- **`shell.user`** is whose shells, scripts and files they are while nobody is signed in
  at the screen, as on a server. Never root; empty for nobody, as on Windows. Only
  a Linux machine has it. Locking `shell.enabled` or `shell.command` locks it too.
- **`shell.system`** lets the owner, and never a share, open shells and run
  scripts as **root**, as it does SYSTEM on Windows.
- **`relay.url`** is where its relay is, which enrolling writes there.
- **The primary display** is the one at the top left, at 0,0.
- **A file others can write to** is ignored, and shells and files are off.
- Its log is `journalctl -u hawk-agent`.

## A full example

```toml
[[stream]]
quality = "auto"         # auto | low | balanced | high | max

[[displays]]
shareable = "all"        # all | primary

[[audio]]
enabled = true           # what the machine plays goes to its viewers

[[clipboard]]
mode = "pull"            # off | pull | sync
max_size = 262144        # bytes of text, at most 262144 (256 KB)
view_pull = false        # let view-only shares read it too
images = true            # pictures too, as PNG of up to 8 MB

[[files]]
enabled = true
drop_dir = ""            # empty: the signed-in user's Downloads\Hawk
max_size = 1073741824    # bytes per file, either way; at most 64 GiB

[[shell]]
enabled = true
command = "powershell.exe -NoLogo"   # or pwsh.exe, cmd.exe, ...
system = false           # let the owner open shells as SYSTEM
keep_minutes = 480       # how long a shell goes on after its viewer leaves

[[scripts]]
enabled = true           # scripts, where shells are on

[[metrics]]
enabled = true           # the Analytics, Processes and Inventory tabs
history_days = 7         # how long the machine keeps its history, 1 to 90

[[locked]]               # what the Config tab may only read; see below
keys = ["shell.enabled", "shell.command", "shell.system", "scripts.enabled", "files.enabled",
        "files.drop_dir", "relay.url", "update.manifest_url", "update.public_key"]
```

## From the dashboard

The machine's **Config** tab shows this file as a form, with each
setting's default and a line about it. It needs a live connection to the
machine, and a machine whose agent is new enough (older ones don't show
it).

- **Control** shares can read it. Only the **owner** can change it, after
  confirming with a fresh code, as with power actions.
- The change is end-to-end encrypted. The machine checks it against the
  same rules it uses at startup and refuses it, saying why, if anything is
  wrong. Only the lines that change are rewritten; comments stay.
- The clipboard settings, `displays.shareable` and `audio.enabled` take effect **at once** (the
  picture pauses for a moment while the machine's capture restarts), and
  so does `stream.quality`, without a pause, unless a viewer picked a
  preset for the stream that's running.
  Settings marked **after restart** take effect when the agent next
  starts. Viewers already connected see a clipboard change in their menu
  the next time they connect, but the machine holds them to it at once.
- If the file was edited on the machine since the tab loaded it, the
  change is refused and the tab shows the file as it is now.

**Locked settings** can only be changed at the machine. By default those
are the ones that widen what the machine allows: `shell.enabled`,
`shell.command`, `shell.system`, `scripts.enabled`, `files.enabled`, `files.drop_dir`, `relay.url`,
`update.manifest_url`, `update.public_key` and `displays.shareable`. A
`[[locked]]` table
replaces that list: add `clipboard.mode` to keep the clipboard as you set
it here, or leave `keys = []` to let the owner change everything from the
dashboard. A name in it that isn't a setting locks everything, so a typo
can't unlock anything, and a list that has `shell.enabled` or
`shell.command` locks `shell.system` too. One that has `shell.enabled` also
locks `scripts.enabled`.

## Audio

What the machine plays (its default output device, or the one a viewer
with control chose for the stream) goes to everyone watching, with the
picture. Anyone who may watch hears it, view-only shares
included. `enabled = false` keeps the room's sound in the room. A config
that doesn't parse turns sound off too.

## Clipboard

Text, and pictures unless `images = false`. The two directions are
treated differently:

- **Pasting into the machine** needs control access. It's input in all
  but name.
- **Reading the machine's clipboard** depends on `mode`:

| `mode` | What viewers get |
|---|---|
| `off` | Nothing, either way. |
| `pull` (default) | They choose **Clipboard ▾ → Copy the machine's clipboard to mine** to read it once. Each read is logged. |
| `sync` | Every copy on the machine is sent to viewers allowed to read it. |

View-only shares can never paste, and can read only with
`view_pull = true`.

Pictures follow the same rules as text, and go as PNG: up to 8 MB, and
8K pixels (7680×4320, or 16384 on a side). A larger one is skipped, and
the viewer told so; it's never cut down. When the clipboard holds text as
well as a picture (cells copied from a spreadsheet), the text goes. A
picture pasted into the machine goes on its clipboard in the formats
Windows apps paste from (`PNG`, `CF_DIBV5`, and `CF_DIB` laid over white
for those that ignore transparency). Machines and dashboards from before
pictures stay text-only.

## Files

File transfer goes through **one folder**, never an arbitrary path:
uploads land in it, and only its contents can be downloaded. Every file
operation runs as the signed-in user, never as SYSTEM. Files dropped on the
screen by someone with control are then dragged from there to where they let
go, which they could also do with the mouse.

- `drop_dir` must be an absolute path, and may use the user's environment
  variables. Write it as a literal string with single quotes, or double
  the backslashes:

  ```toml
  drop_dir = '%USERPROFILE%\Desktop\Drop'
  drop_dir = "D:\\Shared\\Hawk"
  ```

  `"D:\Shared"` doesn't parse (`\S` is an invalid escape), so file
  transfer would be off.
- `max_size` caps each file, in both directions, and each folder as a whole.

## Shell

Gives a terminal on the machine to the owner and to **Terminal only** shares.

- The viewer picks an installed shell: Windows PowerShell, PowerShell 7
  (from its normal installer, in Program Files) or Command Prompt, in 64 or
  32 bits. `command` is the one offered as **Machine's default**.
- The shell runs **as the signed-in user**, and only while someone is
  signed in, unless `system` is on.
- **`system = true`** lets the machine's **owner**, and never a share, open
  shells as SYSTEM instead. They work with nobody signed in, such as after a
  restart, and have full control of the PC, so it's off by default and can
  only be turned on at the PC unless you unlock it. `command` never runs as SYSTEM, only the
  installed shells.
- **Leaving doesn't end a shell.** It runs on without a viewer for
  `keep_minutes` (8 hours unless you change it, at most 7 days), and the same
  account can come back to it from any device. `0` ends it as its viewer
  leaves.
- **Close**, that time running out, the share expiring or being revoked, and
  the PC or the agent restarting all end it, with everything it started.
  A one-viewing share's shells end when it leaves.
- Each account can have 4 shells, and the machine 8, counting the ones left
  running.
- Every shell is logged on the machine with who opened it, which one, as
  which account and for how long. What's typed
  isn't.

## Scripts

[Scripts](/docs/using#scripts) run for whoever may open a shell: the owner and
**Terminal only** shares, but not one-viewing shares. They need `shell.enabled`,
and `enabled = false` in `[[scripts]]` turns them off while shells stay on.

- They run **as the signed-in user**, and fail with nobody signed in. As SYSTEM
  only when the owner asks for it and `shell.system` is on.
- The owner can put them [on a schedule](/docs/using#on-a-schedule), which the
  machine keeps and runs by itself. Turning scripts or shells off stops those
  too, and turning `shell.system` off those that run as SYSTEM.
- The machine keeps the last hundred, with the last 256 KB each printed, in
  `C:\ProgramData\HawkAgent\scripts`. Viewers can't delete them; removing the
  machine does.
- What's kept has who sent each, whether it ran as SYSTEM and how it ended. The
  agent's log has its name and how it ended too.

## Metrics

The machine's health for the **Analytics** and **Processes** tabs, and what's
in it for **Inventory**. On by default: nothing leaves the machine unless someone allowed asks for it.

- The machine samples itself once a second and keeps the history itself,
  in `C:\ProgramData\HawkAgent\metrics`: every second for the last
  hour, every minute for `history_days` (about 100 KB a day). Nothing is
  stored on the relay.
- `enabled = false` stops the sampling and closes these tabs for everyone.
- See [Analytics](/docs/analytics) for what's measured and who can see it.

## Displays

`[[displays]] shareable` is which screens viewers can see and choose from
(see [Using a machine](/docs/using#displays)):

- `all`, the default: every screen of the machine.
- `primary`: only the one Windows calls the main display. The others are
  never captured, not even in **All displays**, and nobody is told they exist, the owner included. A
  window moved onto the main display is seen, wherever it was before.

A value it doesn't know is logged, and only the primary display is shared.

## Stream quality

`[[stream]] quality` is how the picture is encoded until a viewer with
control picks another preset from **Quality ▾** in the live view (see
[Using a machine](/docs/using#quality)):

| Preset     | Bitrate                          | Frame rate |
| ---------- | -------------------------------- | ---------- |
| `auto`     | follows the connection, 0.5–12 Mb/s, starting at 4 | 60 |
| `low`      | 1 Mb/s                           | 30         |
| `balanced` | 4 Mb/s                           | 60         |
| `high`     | 8 Mb/s                           | 60         |
| `max`      | 16 Mb/s                          | 60         |

The default is `auto`. A value it doesn't know is logged, and the stream
stays on `auto`.
