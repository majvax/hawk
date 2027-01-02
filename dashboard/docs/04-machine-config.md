# Machine config file

Some things are decided by the machine itself, never by the relay:
whether its clipboard can be read, whether files can be sent to it, and
whether it gives out shells. They're set in a file on the machine:

```
C:\ProgramData\HawkAgent\config.toml
```

The agent reads the file **when it starts**. After editing it by hand, restart
its service, from an elevated PowerShell:

```powershell
Restart-Service HawkAgent
```

It can also be changed from the dashboard, in the machine's
**Settings** (see [below](/docs/machine-config#from-the-dashboard)), or for many machines
at once, with the [settings of their fleet](/docs/fleets#settings). Neither needs a restart.

With no file, every feature has its defaults: sound **on**, clipboard
**pull**, file transfer **off**, shells **off**.

**A mistake never opens up more than the defaults.** A file that doesn't
parse, an unknown value, or the same table written twice turns that
feature **off**, and the log says why
(`C:\ProgramData\HawkAgent\hawk-agent.log`, lines starting `config:`).

## At the machine

What your [fleet](/docs/fleets#settings) sets counts more than this file. To see what really
applies, and who decided it:

```sh
hawk-setup status
sudo hawk-agent status
```

The first is for Windows, as an administrator; the second for Linux. Both say, for example,
`Terminals and scripts: On (set by Paris)`.

On Windows, `hawk-setup`'s window shows it too, under **Change relay, features or enroll again**:

![What this PC allows, in hawk-setup's window: terminals are on, set by the fleet Paris, which says how to decide it here](images/setup-by-fleet.png)

Whoever is at the machine has the last word on what lets people do more: with **Turning these on
from afar** on **Never**, what the fleet turned on no longer counts. What it turned off stays off.

## On Linux

A [Linux machine](/docs/machine#linux-machines) has the same file, with the
same rules, in `/etc/hawk-agent/config.toml`. `hawk-agent` reads it when it
starts:

```sh
sudo systemctl restart hawk-agent
```

It has the tables for what it can do so far: `[[clipboard]]`, `[[stream]]`,
`[[displays]]`, `[[files]]`, `[[shell]]`, `[[scripts]]`, `[[metrics]]`, `[[relay]]`,
`[[remote]]` and `[[locked]]`. What differs:

- **A table or a setting it doesn't have is a mistake**, `[[audio]]`
  included. An unknown table also locks every setting.
- **`files.drop_dir`** starts with `/`, or with `~/` for the user's home. Empty, it's
  `Hawk` in their downloads.
- **`shell.command`** is empty for your login shell. Anything else is a command
  line that shell runs, such as `tmux new -A -s hawk`.
- **`shell.system`** allows shells and scripts as **root** to the owner and those
  they ticked it for, as it does SYSTEM on Windows.
- **`relay.url`** is where its relay is, which enrolling writes there.
- **The primary display** is the one at the top left, at 0,0.
- **A file others can write to** is ignored, and shells, files and the
  clipboard are off.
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
images = true            # pictures too, as PNG of up to 8 MB

[[files]]
enabled = true
drop_dir = ""            # empty: Downloads\Hawk of the account it's for
max_size = 1073741824    # bytes per file, either way; at most 64 GiB

[[shell]]
enabled = true
command = "powershell.exe -NoLogo"   # or pwsh.exe, cmd.exe, ...
system = false           # allow shells as SYSTEM, to those who may
keep_minutes = 480       # how long a shell goes on after its viewer leaves

[[scripts]]
enabled = true           # scripts, where shells are on

[[metrics]]
enabled = true           # analytics, processes, hardware and programs
history_days = 7         # how long the machine keeps its history, 1 to 90

[[remote]]
loosen = "machine"       # auto | wait | machine: where terminals, files and the like can be turned on
access = "auto"          # auto | wait | accept: when somebody given access here has it
wait_hours = 24          # how long "wait" is, 1 to 720

[[locked]]               # what can only be changed here; see below
keys = ["shell.command", "files.drop_dir", "relay.url", "update.manifest_url", "update.public_key"]
```

## From the dashboard

The machine's **Settings** put the few that matter first, in plain words, with what your fleet
or the machine itself decides marked under each. Everything else in this file is under
**Advanced**, by the names it has here.

![A machine's settings: what it's for, then terminals off, set by its fleet, files, screens, clipboard and sound, then who decides on changes from afar](images/machine-settings.png)

They need a live connection to the machine.

- Those with *See its config* can read it, and those with *Change its config* change it,
  after confirming with a fresh code, as with power actions. Change as many as you like, then
  press **Save** at the bottom of the page.
- The change is end-to-end encrypted. The machine checks it against the
  same rules it uses at startup and refuses it, saying why, if anything is
  wrong. Only the lines that change are rewritten; comments stay.
- Changes take effect **at once**. The picture may pause for a moment, and turning
  terminals, scripts, files or metrics on or off connects the machine again, which takes a second.
  Terminals that are open stay, unless it's terminals you turn off. A setting marked **after
  restart** waits until the agent next starts.
- A setting marked with a fleet's name, such as **Set by Paris**, is
  [decided there](/docs/fleets#settings). What the file says about it doesn't count
  meanwhile, and can't be changed here.
- If the file was edited on the machine since the page loaded it, the
  change is refused and the page shows the file as it is now.

### What it's for

Above them, **What it's for** fills these settings in at once. Nothing changes until you save,
and you can still change each one.

| | What it allows |
|---|---|
| **Recommended** | Its screen, mouse and keyboard, and little else. As Hawk and your [relay](/docs/relay#recommend-settings-for-new-machines) recommend. |
| **Personal** | Your own computer: terminals and files too. |
| **Server** | One with nobody at it: terminals as System and files too. If you turn something off, its fleet can [turn it on again](#letting-people-do-more-from-afar) a day later. |
| **Family PC** | Someone else's, that you help with: as recommended, but it updates by itself, and people you share it with wait a day. |

What a choice doesn't mention is as recommended, so going from *Server* to *Personal* turns
System off.

- **From here it can't turn on** what only someone at the machine can, as on most machines. It
  says which those are. So choose when you [add the machine](/docs/machine#2-get-an-enrollment-code):
  the setup file, `hawk-setup` and `--profile` all have the same choices.
- **For several machines**, put them in a [fleet](/docs/fleets#settings): its **Settings** have
  the same choices.
- **The machine doesn't know which it is.** It only has the settings. Change one, and it's none
  of these any more.

### More than recommended

Where a setting lets people do more than Hawk recommends, or than your
[relay](/docs/relay#recommend-settings-for-new-machines) does, a line under it says what that
opens, as soon as you pick it. It's only a reminder: if you want terminals on, leave them on.
What a fleet decides has none, since it was agreed to there.

![Files on and every copy sent, each with what it opens and what Hawk recommends](images/looser.png)

## Letting people do more from afar

Whoever gets into your account shouldn't be able to turn on terminals on your computer
from the other side of the world. So these can be turned **off** from anywhere, but
turned **on** only at the machine, unless it allows otherwise:

`shell.enabled`, `shell.system`, `scripts.enabled`, `files.enabled`, and
`displays.shareable` back to `all`.

```toml
[[remote]]
loosen = "auto"          # auto | wait | machine
```

- **`machine`**, the default: only someone at the machine can turn them on, with this file or
  `hawk-setup`. Its settings say **Only someone at the machine can turn it on**.
- **`wait`**: the machine's [fleet](/docs/fleets#settings) can, and it counts a day later. Until
  then it can be [stopped](#what-waits). Its settings say **Its fleet can turn it on, or
  someone at the machine**.
- **`auto`**: from the dashboard and the machine's fleet too, by its owner and those with
  *Loosen settings* ticked. That's for a company's machines, which nobody wants to visit
  one by one.

**It only goes one way from afar.** It can be set from `auto` to `wait` to `machine` in the
dashboard, and from then on only someone at the machine can set it back. `access`, `wait_hours`
and `update.policy` work the same way: only stricter, or longer.

To answer it while installing, use `--loosen-from-afar on`, `wait` or `off`, or choose it in the
setup window.

If something in the file is wrong, nothing can be turned on from afar until it's fixed.

## New access

When you share a machine or put someone in a group, they can use it at once. A machine can be
more careful, so that someone in your account can't quickly let others in:

```toml
[[remote]]
access = "wait"          # auto | wait | accept
wait_hours = 24
```

- **`auto`**, the default: at once.
- **`wait`**: a day later, or however long `wait_hours` says.
- **`accept`**: once someone at the machine accepts it.

It's for whatever gives somebody more: a share, a group, another tick, a later end. **Taking
away always counts at once.** The owner of the fleet has everything from the start.

While installing it's `--new-access auto`, `wait` or `accept`, or **New access counts** in the
setup window.

### What waits

![What waits on the machines of the fleet Paris: somebody new, until it's accepted there, and terminals, until the next day](images/waiting.png)

- **Everyone who could stop it is told**, by the ways their
  [alerts](/docs/analytics#alerts) go, or by email.
- **It's listed under Waiting**, on the fleet's page and in the machine's **Access** tab, with
  who it's from and when it counts.
- **To stop it, take it back:** end the share, take them out of the group, or change the
  setting back.
- **To have it now, accept it at the machine**, as its administrator. On Windows, open
  `hawk-setup` and press **Accept**, or use the first command here. On Linux, use the second:

  ```sh
  hawk-setup waiting --accept
  sudo hawk-agent waiting --accept
  ```

  Without `--accept`, they only list what waits.
- **Someone new who connects too early** is told that it still waits, and until when. A share
  for one visit isn't used up by that.

The machine keeps to this itself, by its own clock, so the relay can't shorten it.

## Locked settings

These can only be changed at the machine, either way, whatever `loosen` says:
`shell.command`, `files.drop_dir`, `relay.url`, `update.manifest_url` and
`update.public_key`.

A `[[locked]]` table replaces that list. Add `clipboard.mode` to keep the clipboard as you
set it here, whatever its fleet says, or leave `keys = []` to lock nothing. A name in it that
isn't a setting locks everything, so a typo can't unlock anything. A list that has
`shell.enabled` or `shell.command` locks `shell.system` too, and one that has
`shell.enabled` also locks `scripts.enabled`.

## Audio

What the machine plays (its default output device, or the one a viewer
with control chose for the stream) goes to everyone watching, with the
picture. Anyone who may watch hears it, view-only shares
included. `enabled = false` keeps the room's sound in the room. A config
that doesn't parse turns sound off too.

## Clipboard

Text, and pictures unless `images = false`. The two directions are
treated differently:

- **Pasting into the machine** takes *Paste into it*.
- **Reading the machine's clipboard** takes *Read the clipboard*, and depends on
  `mode`:

| `mode` | What viewers get |
|---|---|
| `off` | Nothing, either way. |
| `pull` (default) | They choose **Clipboard ▾ → Copy the machine's clipboard to mine** to read it once. Each read is logged. |
| `sync` | Every copy on the machine is sent to viewers allowed to read it. |

Pictures follow the same rules as text, and go as PNG: up to 8 MB, and
8K pixels (7680×4320, or 16384 on a side). A larger one is skipped, and
the viewer told so; it's never cut down. When the clipboard holds text as
well as a picture (cells copied from a spreadsheet), the text goes. A
picture pasted into the machine goes on its clipboard in the formats
Windows apps paste from (`PNG`, `CF_DIBV5`, and `CF_DIB` laid over white
for those that ignore transparency), and on Linux as `image/png`. Machines and dashboards from before
pictures stay text-only.

## Files

File transfer goes through **one folder**, never an arbitrary path:
uploads land in it, and only its contents can be downloaded. Every file
operation runs as the signed-in user or the account that was chosen, never as SYSTEM, and
each account has a folder of its own unless `drop_dir` is the same for all. Files dropped on the
screen by someone with control are then dragged from there to where they let
go, which they could also do with the mouse.

- `drop_dir` must be an absolute path, and may use the account's environment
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

Gives a terminal on the machine to the owner and to those they ticked **Terminal** for.

- The viewer picks an installed shell: Windows PowerShell, PowerShell 7
  (from its normal installer, in Program Files) or Command Prompt, in 64 or
  32 bits. `command` is the one offered as **Machine's default**.
- The shell runs **as the signed-in user**, or as [another account](/docs/sharing#as-whom)
  by its name for those who may, also with nobody signed in. That account's password isn't
  asked for, except of those who may only use accounts
  [with their password](/docs/sharing#with-its-password). Even an administrator's shell isn't
  elevated, and one opened without a password while they aren't signed in has no access to
  network shares.
- **`system = true`** allows shells as SYSTEM too, to the machine's owner and those
  they ticked **Terminal as System** for. They have full control of the PC, so it's off by default and can
  only be turned on at the PC unless it [allows that from afar](/docs/machine-config#letting-people-do-more-from-afar). `command` never runs as SYSTEM, only the
  installed shells.
- **Leaving doesn't end a shell.** It runs on without a viewer for
  `keep_minutes` (8 hours unless you change it, at most 7 days), and the same
  account can come back to it from any device. `0` ends it as its viewer
  leaves.
- **Close**, that time running out, the share expiring or being revoked, and
  the PC or the agent restarting all end it, with everything it started.
  The shells of a share for one visit end when it leaves.
- Each account can have 4 shells, and the machine 8, counting the ones left
  running.
- Every shell is logged on the machine with who opened it, which one, as
  which account and for how long. What's typed
  isn't.

## Scripts

[Scripts](/docs/using#scripts) run for the owner and those they ticked **Run
scripts** for, but not with a share for one visit. They need `shell.enabled`,
and `enabled = false` in `[[scripts]]` turns them off while shells stay on.

- They run **as the signed-in user**, and fail with nobody signed in, or as another
  account by its name, which needs nobody. As SYSTEM
  only when whoever sends it may and asks for it, and `shell.system` is on.
- With **Schedules** ticked they can be put [on a schedule](/docs/using#on-a-schedule), which the
  machine keeps and runs by itself. Turning scripts or shells off stops those
  too, and turning `shell.system` off those that run as SYSTEM.
- The machine keeps the last hundred, with the last 256 KB each printed, in
  `C:\ProgramData\HawkAgent\scripts`. Viewers can't delete them; removing the
  machine does.
- What's kept has who sent each, which account it ran as and how it ended. The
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
