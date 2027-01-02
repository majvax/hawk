# Adding a machine

For Linux, see [Linux machines](#linux-machines).

Each Windows PC you want to reach runs the **agent**, `hawk-agent`: a
Windows service that starts at boot. When someone watches, it launches `hawk-capture`
into the signed-in user's session, which captures the screen and replays
the viewer's mouse and keyboard.

It encodes the screen with the graphics card if it can, otherwise with the
processor, at up to 30 frames a second: a virtual machine or a server works
too. Windows' **N** editions and some of Windows Server come without the video
encoder it needs then: add the *Media Feature Pack* or the *Media Foundation*
feature.

## 1. Get hawk-setup

Download `hawk-setup-<version>-windows-x64.exe` from the project's
releases. It's the whole install: it fetches the agent from the same
release, checks it against the release's signature, and sets it up.

Windows may warn that the file is from an unknown publisher: the releases
aren't signed with a Windows code-signing certificate. The signature that
matters to Hawk is checked by hawk-setup itself, on everything it
installs.

## 2. Get an enrollment code

In the dashboard: **Machines → Add machine**. It shows a one-time code,
valid for an hour, with your relay's address and key pin. To put the machine in a fleet
inside yours, or in somebody else's where you may, open that one on the
[Fleets](/docs/fleets) page and press **Add a machine** there.

Press **Save the setup file** and put the file in the same folder as
`hawk-setup.exe` on the PC: it holds all three, so there's nothing to copy.
Until the code is used or expires, whoever has the file can add a machine to
your fleet, so don't leave it anywhere shared. It's useless afterwards.

Say **what the machine is for** first: *Recommended* starts with little, *Personal* and
*Server* with terminals and files, and *Family PC* is for someone you help. It goes in the file
and in the commands below it. See [What it's for](/docs/machine-config#what-its-for).

![Add a machine in the dashboard: the code, what the machine is for, Save the setup file, and the same values to copy](images/add-machine.png)

The code is made in your browser, and the relay only ever sees its hash.
**Leave this browser tab open** until the machine shows up: this browser
uses the code to check the machine's key, and vouches for it on its own.

From a terminal, [`hawk add`](/docs/hawk#add-a-machine) does the same.

## 3. Install the agent

Run `hawk-setup.exe`. If the setup file is next to it, it offers to set up
the PC with that relay, named on the button. **Check that it's yours**:
whoever made the file will be able to see and control the PC. Without a
file, choose **Set up this PC** and enter the relay's address, its key pin
and the code. On a PC that already has Hawk, the file isn't offered.

![hawk-setup offering to set up the PC with relay.example.com, from the file next to it](images/setup-window.png)

It then checks everything before it changes anything:

- that it's running as an administrator, on Windows 10 1809 or later;
- whether there's a TPM for the machine's key;
- that the relay answers, **with the key you pinned**.

Then it asks [what this PC is for](/docs/machine-config#what-its-for), and lists what that
allows. **Recommended** starts with little: you can see and use the PC, and terminals, files
and System are off until somebody at the PC turns them on. What comes from your
[relay](/docs/relay#recommend-settings-for-new-machines) or from the setup file is marked, and
whoever is at the PC can choose otherwise.

![What this PC allows as a Personal one: terminals and files on, and the rest as recommended](images/setup-profile.png)

With **Choose myself**, each choice that's looser says what it lets someone do. If anything is
looser than recommended, the last page lists it before anything is installed.

Then it installs to `C:\Program Files\Hawk\Agent`, registers `HawkAgent`
(LocalSystem, starts at boot, restarts if it ever fails), lets services
press `Ctrl+Alt+Del` (Windows' `SoftwareSASGeneration` policy, for
[Ctrl+Alt+Del](/docs/using#ctrl-alt-del) from the live view; left alone if
it already allows that), and shows the machine enrolling. The agent:

- creates the machine's key **inside the TPM**, where it can't be copied
  off the PC. Without a usable TPM, it uses the Windows software key store
  instead. The dashboard shows which.
- connects to the relay, proves it holds the key, and enrolls. The code
  file is deleted once used.
- checks that the fleet it's added to is the one the code was made for, and from then on
  lets in only its owner and those its [groups and shares](/docs/fleets) let in.

The machine appears in your list within a few seconds, and the browser that made the
code adds it to the fleet. If you have two-factor on, that can ask for a fresh code.

### From a terminal

The dashboard shows the same install as one command, for scripts and PCs
you reach without a screen. In an elevated terminal:

```powershell
hawk-setup install agent --relay relay.example.com --pin wqsPIpg8...xW0= --code 7K3QD-WX2MP-4HZ8R-QN1CV-B6T2J
```

| Option | Meaning |
|---|---|
| `--relay` | The relay's address, as the dashboard shows it. |
| `--pin` | The relay's TLS key pin. Repeat it to also accept the next key ahead of a change. Without one the machine checks only the certificate, which has to be from a CA it trusts. |
| `--code` | The one-time code. Needed the first time, or to enroll again after removing the machine. |
| `--setup-file` | The file the dashboard saves, instead of the three above. It can also say what a new machine allows. |
| `--profile` | `recommended`, `personal`, `server` or `family`: [what the PC is for](/docs/machine-config#what-its-for), which fills in the settings below that you leave out. Left out, a new machine is as recommended, and a repair keeps what's set. |
| `--updates` | `notify` (default), `auto` or `off`. See [Updates](/docs/updates). |
| `--files` | `on` or `off`: file transfer into and out of one folder. Off on a new machine; left out, a repair keeps what's set. |
| `--shell` | `on` or `off`: a shell for the owner and those they allow one. Off on a new machine; left out, a repair keeps what's set. |
| `--system` | `on` or `off`: shells as System too, for those who may. Off on a new machine; left out, a repair keeps what's set. |
| `--screens` | `all` or `primary`: which screens can be watched. `all` on a new machine; left out, a repair keeps what's set. |
| `--clipboard` | `sync`, `pull` or `off`: whether [what's copied on the PC](/docs/machine-config#clipboard) can be read. `pull` on a new machine; left out, a repair keeps what's set. |
| `--loosen-from-afar` | `on`, `wait` or `off`: whether shells, files and whatever else lets people do more can be turned on [from the dashboard and its fleet](/docs/machine-config#letting-people-do-more-from-afar), or only at the PC. With `wait`, its fleet can, and it counts a day later. Off on a new machine; left out, a repair keeps what's set. |
| `--new-access` | `auto`, `wait` or `accept`: whether somebody who's given access has it [at once, a day later, or once it's accepted at the PC](/docs/machine-config#new-access). `auto` on a new machine; left out, a repair keeps what's set. |
| `--quiet` | Print only warnings and errors. |

What's left out on a new machine is as recommended, by Hawk and by your
[relay](/docs/relay#recommend-settings-for-new-machines). It ends by saying what's looser than
that, and what it lets someone do.

Run it again with a different `--relay` or `--pin` to change them; the
enrollment is kept. Without `--code`, an enrolled machine stays enrolled.

## 4. Add it yourself, if needed

Normally the browser that made the code adds the machine on its own.
If the machine shows **Not added** (you enrolled it from another browser,
or closed the tab), nobody can use it, you included, until you check its key yourself:

1. Open the machine and note the fingerprint.
2. On the PC, find the line `machine key fingerprint` in
   `C:\ProgramData\HawkAgent\hawk-agent.log`.
3. If they match, press **The fingerprints match: add it**. With several fleets, choose
   which one it goes in first.

If the dashboard says the key doesn't match the code you made, don't
trust it: remove the machine and enroll it again with a new code.

## Many machines

A code adds one machine. For a whole office, make **one setup file for all of them**, and
send it out with whatever installs programs on your computers, or put it in their image.

1. On the [Fleets](/docs/fleets) page, open the fleet they go in. Under **Setup files for
   many machines**, press **New file**.
2. Give it a name, and say how many machines it may add at most and for how long it works.
3. Choose [what they're for](/docs/machine-config#what-its-for). That's what they allow from
   the start.
4. Choose whether terminals, files and the rest can be turned on later **from the fleet's
   settings**, for all of them. With *At once*, one change
   does it for all. With *A day later*, there's a day to stop it. With *Never*, somebody has to
   go to each computer, so think about it before you install 500.
5. Press **Make the file**, then **Save the setup file**. It can't be shown again.

From a terminal, it's [`hawk setup-file new`](/docs/hawk#many-machines-at-once).

![One setup file for up to 4 machines, just made: Save the setup file, and the commands for Windows and Linux](images/setup-file-many.png)

On each computer, with the file in the same folder, as an administrator:

```powershell
hawk-setup install agent --setup-file hawk-setup-relay.example.com.json
```

```sh
sudo ./hawk-setup install agent --setup-file hawk-setup-relay.example.com.json
```

It asks nothing, and there's nothing to approve: the machine is in the fleet a few seconds
later, under the computer's name. Running it again on a machine that's in the fleet already
adds nothing, so a deployment tool can repeat it. The [options](#from-a-terminal) still work,
and count more than what's in the file. Running `hawk-setup.exe` beside it does the same
with a window.

- **Whoever has the file can add a machine to that fleet**, up to as many as you said. They
  can't see or control the others with it. But every machine reads its fleet's list, with the
  [names and people in it](/docs/fleets#good-to-know), and gets the scripts you send to the whole
  fleet. So keep the file where only those who set up computers can read it, and take it out of
  the image or folder once they're done.
- **The list on the fleet's page** says how many machines each file added. **Stop** one as
  soon as you don't need it: it adds no more, and the machines it added stay. If one is there
  that isn't yours, remove it.
- It stops by itself once it's used up or over, or if whoever made it may no longer *Add
  machines* there.
- It takes a confirmed email address, if your relay sends mail, and your relay's
  [limit of machines](/docs/relay#limits-for-each-account) still counts.
- **Make the image without enrolling it.** Put the program and the file in, and run the
  command on each computer once it has its own name: copies of an enrolled machine would all
  be the same one.

## Linux machines

On Linux you get a **terminal**, **[files](#files)**, its
[**analytics**](/docs/analytics), and on some desktops the **screen**, with the
mouse, keyboard, clipboard and sound. The agent is one program,
`hawk-agent`, which runs as a service, as on Windows.

![A Linux desktop in the app, with two terminals side by side](images/linux-screen.png)

![A Linux machine's terminal in the dashboard, with a few commands run](images/linux-terminal.png)

1. Download `hawk-setup-<version>-linux-x64` (or `arm64`) from the releases,
   and in that folder:

   ```sh
   install -m755 hawk-setup-*-linux-x64 hawk-setup
   ```

2. In the dashboard, **Machines → Add machine**, and run the Linux command it
   shows, in the same folder:

   ```sh
   sudo ./hawk-setup install agent --relay relay.example.com --pin wqsPIpg8...xW0= --code 7K3QD-WX2MP-4HZ8R-QN1CV-B6T2J
   ```

   **Shells, scripts and files are off**, as on Windows, unless you said it's a personal
   computer or a server (`--profile personal`, `--profile server`). Add `--shell on` or
   `--files on` to have only those, or turn them on later in its
   [config file](#its-config-file). With `--loosen-from-afar on`, you can turn
   them on from the dashboard too. The [other options](#from-a-terminal) are the same as on
   Windows, but that there's one `--pin`, and only with a code. What you leave out is as Hawk and
   your relay recommend, and it says what's looser than that.

That's all: `hawk-setup` gets the agent from the releases, checks that it's signed, and has it
run now and whenever the machine does. It needs systemd, which
most distributions have. Its log is `journalctl -u hawk-agent`.

**To change something** later, run `sudo hawk-setup install agent` with only that, such as
`--updates auto`, from any folder. It's in `/usr/local/bin` now, and the machine stays
enrolled. It puts the newest version in place as well.

### Whose shells they are

The agent runs as root, and what it starts doesn't. A shell, a script or a drop folder is
always that of one of the machine's accounts, as on Windows:

- **The signed-in user's**, whoever sits at the screen, unless you choose another. That
  user can't read this machine's key or change its config file without `sudo`.
- **Another account's**, by its name: `web`, say. It needs nobody signed in, so it's how
  to use a server. You can choose any person's account on your own machines, and others
  those you [shared](/docs/sharing#as-whom). They can also be let use only the accounts
  [they know the password of](/docs/sharing#with-its-password).
- **Root's** are for the owner and those they ticked them for, and off unless
  `system = true` under `[[shell]]` allows them. Asking for `root` by its name doesn't get
  around that, and neither does a service's account.

An account that has `sudo` without a password is as good as root.

![Choosing root for a new shell on a Linux machine, with a warning](images/linux-root-shell.png)

### Files

**Files** sends files to the machine, and downloads those in its drop
folder: `Hawk`, in the downloads of the signed-in user, or of the account you choose
under **Whose files**. Drop files or whole folders
there, or press **Send files**. It works without a desktop too.

![The files of a Linux server: a file and a folder just sent, and the files to download](images/linux-files.png)

They're off until you turn them on: `sudo hawk-setup install agent --files on`, or
`enabled = true` under [`[[files]]`](/docs/machine-config#files).

- **Another folder** is `drop_dir`. Only what's directly in it can be downloaded,
  no links or folders.
- **Everything is done as that account**, never as root: it can read and write what's
  sent, and nothing goes where it couldn't put it itself.
- **Dropped on the screen**, files go to that folder as well, not to what's under
  the pointer.
- **They're never executable**, and never replace one that's there: the new one
  becomes `name (1).ext`.

### The screen

It needs:

- **Hyprland, Sway** or another desktop with wlroots' protocols
  (`wlr-screencopy`, `virtual-pointer`, `virtual-keyboard`, and `wlr-data-control` for
  the clipboard). GNOME and KDE
  don't have them, and neither does X11: there you get the rest without it.
- **`ffmpeg`** 5.1 or later, from your distribution. It encodes with the
  graphics card if it can, otherwise with the processor.
- **PipeWire or PulseAudio**, for the sound. Most desktops have one of them; with PipeWire,
  it also needs `pipewire-pulse`.

Its log says which it is: `the screen can be watched`, or why not. It finds the
desktop by itself once you sign in, within 15 seconds.

- **Nobody is asked first**, so that you can get in while you're away. The
  agent itself decides who may: you, and whoever you share the machine with.
- **To keep it to shells**, run `sudo systemctl edit hawk-agent`, add this, and
  restart it:

  ```ini
  [Service]
  ExecStart=
  ExecStart=/usr/local/bin/hawk-agent run --no-screen
  ```

- **The sign-in screen isn't there**: it shows the desktop once somebody is
  signed in, and follows when another user takes over the screen.
- **[The clipboard](/docs/using#clipboard)** is there while someone watches, for text and
  pictures. What you pasted stays until something else is copied there, also after you leave.
- **[The sound](/docs/using#sound)** is what the signed-in user's output plays, never a
  microphone. It's only listened to while someone watches who may hear it. Your desktop may
  show that something records, as it can't tell the two apart.
- **Several screens** are shown one at a time. *All displays* changes nothing
  yet.

![Typing on that desktop from a phone](images/linux-phone.png)

### Its config file

What viewers may do is decided on the machine, by the same
[config file](/docs/machine-config#on-linux) as on Windows, with the same
defaults and the same locked settings. It's `/etc/hawk-agent/config.toml`, which
only root can change, and those who may see and change it in the machine's
[**Settings**](/docs/machine-config#from-the-dashboard).

To turn shells on, set `enabled = true` under `[[shell]]`, then restart it:

```sh
sudo systemctl restart hawk-agent
```

### Good to know

- **Shells** have that user's login shell and its history. They go on for 8 hours
  without anyone watching (`keep_minutes`), and end with the service, so also
  when it restarts.
- **Sharing** has the same [ticks](/docs/sharing#what-they-may-do) as on
  Windows. Without a screen, those about it aren't there.
- **Whoever has a shell, or control, can do whatever that user can.** If they may
  use `sudo` without a password, that's everything, this config file included.
- **[Scripts](/docs/using#scripts)** run as that user too, for whoever has a
  shell. `enabled = false` under `[[scripts]]` keeps them off. Those
  [on a schedule](/docs/using#on-a-schedule) run while the service does, by the
  machine's own clock.
- **[Power](/docs/using#power)** locks it, signs out, and restarts it or turns it off, and has it
  sleep if it can. That's for the installed service only, and never for an agent that
  somebody runs themselves.
- **Its key** is in `/var/lib/hawk-agent`, which only root can read. It isn't
  kept in a TPM, so the dashboard shows *Software*.
- **What it allows**, with what its fleet decides, is what `sudo hawk-agent status` says.
- **Its fingerprint** is what `sudo hawk-agent fingerprint` says, if the dashboard asks.
- **It looks for new versions** once a day, as on Windows, and installs one when somebody
  presses **Update**, or by itself with `--updates auto`. See [Updates](/docs/updates). That
  restarts it, which ends its shells.
- **Remove it** in the dashboard, then `sudo hawk-setup uninstall agent`. That deletes
  the programs, its key and its config too. `--keep-data` keeps the last two.
- **Without systemd**, download `hawk-agent-<version>-linux-x64` instead. Enroll it with `sudo ./hawk-agent enroll` and the same
  options, and have your init system start `hawk-agent run` as root. Run as an
  ordinary user, it does everything as that user, and keeps its key and config in
  `~/.local/state/hawk-agent`: whoever has a shell there can change them.

## Where things are on the PC

| Path | What |
|---|---|
| `C:\Program Files\Hawk\Agent` | The agent, its capture helper and hawk-setup. |
| `C:\ProgramData\HawkAgent\hawk-agent.log` | The agent's log. It has no console window; look here. |
| `C:\ProgramData\HawkAgent\config.toml` | What the machine allows. See [Machine config file](/docs/machine-config). |
| `C:\ProgramData\HawkAgent\machine.txt` | Which machine it enrolled as, and its key's name. Not secret. |
| `C:\ProgramData\HawkAgent\fleet.jsonl` | Its fleet's signed list of changes: who may do what here. |
| `C:\ProgramData\HawkAgent\access.json` | What isn't in that list, such as which shares for one visit are used up. |
| `C:\ProgramData\HawkAgent\relay-pins.txt` | The relay pins it accepts. |

Only SYSTEM and administrators can read or change anything in
`C:\ProgramData\HawkAgent`: hawk-setup restricts it, so nobody else using
the PC can change what the machine allows.

## Removing or moving a machine

- **Remove** it from the dashboard (in its *Settings*, for the owner and those with *Remove machines*): the relay
  forgets its key, disconnects it, and everyone it was shared with loses
  it.
- **Uninstall** it on the PC: *Settings → Apps → Hawk Agent*,
  or run hawk-setup again and choose **Uninstall**, or from an elevated
  terminal `hawk-setup uninstall agent`. It deletes the machine's key
  from the TPM too; `--keep-data` keeps the key and settings for a
  reinstall. The `Ctrl+Alt+Del` policy goes back to what it was, unless
  it was changed since.

- **Move it to another fleet** under the same top one: on the [Fleets](/docs/fleets) page,
  with **Move to…**. Nothing changes on the machine itself.
- **Move it to another account:** remove it in the dashboard, then enroll
  it again with a code made by the new owner. The old key is deleted from
  the TPM.

## What it needs to work

- **Someone signed in at the PC.** Capture runs in the interactive
  session, so with nobody signed in there's no screen to show. Once
  someone is, the lock screen and UAC prompts are captured and
  controllable too.
- **Outbound access to the relay** on its port. Nothing inbound: no port
  forwarding or firewall rule on the PC.
