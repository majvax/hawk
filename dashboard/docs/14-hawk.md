# From a terminal

`hawk` is Hawk without a window: your machines and how they're doing, a terminal on each,
scripts on many, and files to and from them, from the terminal you're in. It signs in to your
relay like the dashboard and the app do. Use it on **your own computer**, with Linux or Windows.

![hawk with five machines: their state, whose they are, their tags and their version, with the keys to use at the bottom](images/hawk.png)

## Install it

It's one file, from the [releases](https://github.com/majvax/hawk/releases).

### On Linux

It runs on any. Get `hawk-<version>-linux-x64` (or `-arm64`, for an ARM
processor), and put it where your terminal finds programs:

```
install -D -m 755 hawk-*-linux-x64 ~/.local/bin/hawk
```

If `hawk` isn't found then, open a new terminal, or add `~/.local/bin` to your `PATH`.

### On Windows

It needs Windows 10 or 11. Get `hawk-<version>-windows-x64.exe`, and in PowerShell, in the folder
it's in, put it where your terminal finds programs. It needs no administrator:

```powershell
Move-Item hawk-*-windows-x64.exe $env:LOCALAPPDATA\Microsoft\WindowsApps\hawk.exe
```

It isn't signed with a certificate that Windows knows, so Windows may ask before it runs the first
time: **More info**, then **Run anyway**.

### Update or remove it

`hawk update` [updates it](/docs/updates#hawk-in-a-terminal). To remove it, `hawk logout`, then delete
the file.

## Sign in

```
hawk login relay.example.com
```

It asks for your email, your password and, with two-factor, a code. If your relay's
certificate is its own, add its pin: `--pin …`. `hawk` can't use
passkeys yet: if they're all your account has, enter a recovery code.

You stay signed in until `hawk logout`, or until the session ends. The session and your
account's key are kept in your computer's keyring, as the app keeps its own; on Windows, in a
file that only your account there can decrypt. Without a keyring they're forgotten when `hawk` ends. To keep them in a file that only you can read, set
`HAWK_KEEP_IN` to its path.

**Don't sign in on the relay's server.** Your account's key would be beside the relay, and
whoever breaks into it could open your machines. To manage the relay there, use
[`hawk-relay manage`](/docs/relay#manage-it-from-the-terminal); from your own computer, it's
[`hawk relay`](#the-relay).

## All on one screen

`hawk` alone shows your machines and keeps them up to date.

| Key | |
|---|---|
| `↑` `↓` | Choose a machine |
| `Enter` | Open [its page](#a-machines-page) |
| `t` | Open a terminal on it, or go back to the one you left there |
| `n` | Open a new one, even if you left one |
| `Space` | Tick it, to run a script on several. `Esc` unticks them all |
| `s` | Run a script on those that are ticked, or else on the one you're on |
| `h` | [What ran before](#what-ran-before), and what waits for a machine that's off |
| `a` | [Add a new machine](#add-a-machine) |
| `f` | [Fleets](#fleets), [groups](#groups), and changes that [wait for a second person](#a-second-person) |
| `m` | [The relay itself](#the-relay), if your account may run it |
| `/` | Search names, owners and tags. `Esc` shows all again |
| `r` | Try the relay again now, when it can't be reached |
| `q` | Quit |

For a script, type a command, or go down to one you [saved](/docs/using#scripts). It runs as
[`hawk run`](#run-a-script) would.

### A machine's page

![A machine's page: its processor, memory and network over the last hour, its busiest processes, its disks, temperatures and name](images/hawk-machine.png)

`←` and `→` go between what you may see of it:

- **Overview**: its processor, memory and network now and over the last hour, its busiest
  processes, its disks and temperatures.
- **Processes**: all of them. `o` puts them in order by processor, memory or name.
- **Hardware** and **Programs**: what it's made of and what's installed on it.
- **Settings**: [below](#change-something-on-it).
- **Alerts**: [what it tells you about](#alerts) with nobody looking.
- **Access**: [who it's shared with](#share-a-machine), and the groups that reach it.
- **Activity**: what was done on it, and by whom. If you may not see everyone's, it's what you did.

`/` searches a list, `t`, `n` and `s` are as above, and `Esc` goes back. Looking at a machine's
page doesn't count as watching it.

### Change something on it

| Key | |
|---|---|
| `p` | Lock, sign out, sleep, restart or shut down, on a Windows machine |
| `u` | Install the new version of Hawk that's waiting for it |
| `x` | End the process you're on, under **Processes** |

Only what you may do is there. What can't be undone asks first, and takes `y` for yes. With
two-factor, `hawk` asks for a fresh code when your last one is too old.

![A machine's settings: what it allows, in plain words, with what to heed about the one that's being turned on](images/hawk-settings.png)

**Settings** has the ones that matter first, in the [same words](/docs/using) as the dashboard, and then
the rest as the machine's [config](/docs/machine-config) has them. `Enter` changes the one you're
on, and nothing is sent until you press `w`: it then shows every change, and what to heed, to
say yes to. `Esc` drops them. What's greyed out can't be changed from here; go to it to see who can.

### Alerts

![A machine's alerts: what it tells and by which ways, the ways themselves, and what happened lately](images/hawk-alerts.png)

These are the [same alerts](/docs/analytics#alerts) as in the dashboard. `Enter` opens one, to turn it
on, set its limit, and choose who's told. Nothing changes until you press `w`; `Esc` drops it.

**Ways to tell you** are your account's, for all your machines: email, ntfy, a text message,
Discord, Slack or a webhook. **Add a way** adds one, and opening one sends a test or removes it. With
two-factor, adding and removing ask for a fresh code. A phone adds itself, in Hawk's app.

On a machine shared with you, you see what its owner is told about if you may, and not by which ways.

The same as commands: [`hawk alerts` and `hawk ways`](#alerts-as-commands).

## Add a machine

```
hawk add --for server
```

It makes a code and shows the command to run on the new machine, for a PC and for Linux. Once
the machine connects, `hawk` checks its key against the code and puts it in your fleet:

```
On Linux, in the folder with hawk-setup:

sudo ./hawk-setup install agent --relay relay.example.com --code 7K3QD-WX2MP-4HZ8R-QN1CV-B6T2J --profile server

Waiting for it. Ctrl+C stops waiting, and the code still works.
build-1 connected, and its key matches the code.
build-1 is in the fleet, and can be used.
```

| | |
|---|---|
| `--for server` | [What it's for](/docs/machine-config#what-its-for): `recommended` unless you say, `personal`, `server` or `family` |
| `--into Paris` | A fleet inside yours, or somebody else's where you may add machines. `Company / Paris` if several have that name |
| `--setup-file` | Also writes the [setup file](/docs/machine#2-get-an-enrollment-code) in the folder you're in, to put beside `hawk-setup.exe` |

In the full window, press `a`:

![Choosing what the new machine is for, with what that means below](images/hawk-add.png)

- **The code works once, for an hour**, and the relay never sees it. If you don't wait, run `hawk`
  once the machine is installed: for a week, it remembers the code and adds the machine.
- **A machine that says "not added"** used a code from somewhere else. Open it and press `a`: it shows
  the machine's fingerprint, to compare with the one on the machine itself. `x` removes it.
- With two-factor, it can ask for a fresh code from your authenticator app.

For many machines at once, make [one setup file for all of them](#many-machines-at-once).

## Share a machine

```
hawk share build-1 sam@example.com --may health --for 2h
```

It gives [one person one machine](/docs/sharing), in place of what you shared with them there before.
They need an account on the relay, and to have signed in once.

| | |
|---|---|
| `--may health` | What they may do: `watch`, `control`, `terminal`, `health`, `full` or `everything`, as [in the dashboard](/docs/sharing#what-they-may-do) |
| `--for 2h` | For how long: `30m`, `2h`, `3d`, `1w`. Until you take it back, if you don't say |
| `--until 18:00` | Or until when. With a day, it's `"2027-03-01 18:00"` |
| `--from 09:00` | From when, if that's later |
| `--once` | For one visit |

`hawk access build-1` lists who has it, by a share or a group, and `hawk unshare build-1 sam@example.com`
takes a share back.

Instead of one of those words, `--may` takes each thing by its name, with commas between them:
`--may power.restart,terminal.open@account:web`. What they need comes along, and a name that
doesn't exist lists all there are.

In the full window, it's under **Access** on the machine's page:

![Who a machine is shared with, what they may do and until when, and the groups that reach it](images/hawk-access.png)

`Enter` on someone changes what they have, gives them an hour longer, or takes it back. On **Share with
someone**, type their email, then choose what they may do and for how long. **Custom** has a tick for
each thing, and for each of the computer's accounts.

- **The first time**, `hawk` remembers their key and shows its fingerprint. Compare it with the one in
  their **Settings**, over the phone, say. If it ever changes, `hawk` shows both and shares nothing
  until you say that they confirmed the new one.
- With two-factor, it asks for a fresh code when your last one is too old.
- For a team, or more than a few machines, make a [group](#groups).

## Fleets

```
hawk fleet new Paris
hawk move build-1 Paris
hawk fleet set Paris terminals=on files=on
```

A [fleet](/docs/fleets#fleets) holds machines, and other fleets.

| | |
|---|---|
| `hawk fleets` | Your fleets, with how many machines are in each |
| `hawk fleet show NAME` | What's in one, and its settings |
| `hawk fleet new NAME` | Makes one in your own top fleet, or in another with `--in` |
| `hawk fleet rename FLEET NAME` | |
| `hawk fleet remove FLEET` | Once it's empty |
| `hawk move MACHINE FLEET` | Moves a machine. It says which groups reach it there, and which no longer do |
| `hawk rename MACHINE NAME` | As it's listed; on its network it stays the same |
| `hawk remove MACHINE` | Ends everyone's access to it. It needs a new code to come back |
| `hawk fleet own-only NAME` | Lets [only its own groups](#own-permissions-only) reach a fleet or a machine |
| `hawk fleet hand-over FLEET EMAIL` | Offers a top fleet to [its next owner](#hand-a-fleet-over) |
| `hawk setup-file new FLEET` | Makes [one file for many machines](#many-machines-at-once) |

In the full window they're all behind `f`. On a machine's page, `f` moves, renames or removes that
machine, and says who reaches it from above.

![The fleets and groups of Example Ltd, and a change that waits for a second person](images/hawk-fleets.png)

### Settings for a whole fleet

`hawk fleet set` sets something for [every machine in a fleet](/docs/fleets#settings), those added later
included. It says what that does and asks first; `--yes` skips that.

- **`terminals=on`** takes a setting and its value. With nothing after the `=`, each machine goes by
  its own again. Without any, `hawk fleet set Paris` lists what there is.
- **`--for server`** fills several in, as for [one machine](/docs/machine-config#what-its-for):
  `recommended`, `personal`, `server` or `family`.

![The settings of the fleet Paris, filled in as Server, with what's changed and not saved yet](images/hawk-fleet-settings.png)

In the full window, `Enter` changes one, `w` saves, and `Esc` drops what you changed.

### Many machines at once

```
hawk setup-file new Paris --name "Laptops, January" --machines 50 --later a-day-later --for server
```

It writes [one setup file for many machines](/docs/machine#many-machines) in the folder you're in, and
shows the command to run on each of them. They're in the fleet by themselves. The file can't be made
again, and whoever has it can add a machine to that fleet, so keep it safe.

- **`--machines`** is how many it may add at most.
- **`--later`** says whether terminals, files and the rest can be turned on later from the fleet's
  settings: `at-once`, `a-day-later` or `never`. You have to choose, because with `never` somebody
  has to go to each computer.
- **`--for`** is as for [one machine](/docs/machine-config#what-its-for), and **`--lasts`** is how long
  it works: 30 days if you don't say.

`hawk setup-files` lists them, with how many machines each has added. `hawk setup-file stop NAME`
stops one, and its machines stay.

![Making a setup file for many machines, for the fleet Paris](images/hawk-setup-file.png)

### Own permissions only

```
hawk fleet own-only Paris --keep IT
```

Groups that cover what Paris is in [don't reach it any more](/docs/fleets#own-permissions-only), but for
those you `--keep`. It takes a fleet inside another, or a machine, and says who won't reach it before
it asks. `--off` lets them all in again.

![Who reaches Paris from above: only its own permissions, and the group IT](images/hawk-own-only.png)

### Hand a fleet over

`hawk fleet hand-over FLEET EMAIL` offers a top fleet of yours to somebody, who then
[owns it](/docs/fleets#hand-a-fleet-over). With `--stay` you stay as an administrator; otherwise you
keep nothing. Nothing is different until they take it, which they can for 30 days, and `--stop`
takes the offer back.

If one is offered to you, `hawk fleets` says so: `hawk fleet take-over FLEET` takes it, and
`hawk fleet decline FLEET` turns it down.

## Groups

```
hawk group new "Paris technicians" --covers Paris --may terminal
hawk group put "Paris technicians" kim@example.com --for 1w
```

A [group](/docs/fleets#groups) lets all its people do the same, on everything it covers.

| | |
|---|---|
| `hawk groups` | Every group: what its people may do, and where |
| `hawk group show NAME` | One of them, with who is in it and until when |
| `hawk group new NAME` | Makes one. `--covers` is a fleet, with all that's inside it, or a machine, and can be there several times. `--may` is as for [a share](#share-a-machine), with what's for a whole fleet too |
| `hawk group change NAME` | `--name`, `--covers` and `--may` each replace what it had |
| `hawk group remove NAME` | It asks first; `--yes` skips that |
| `hawk group put NAME EMAIL` | Puts someone in it, or changes for how long: `--for`, `--until` and `--from` are as for a share |
| `hawk group take NAME EMAIL` | Takes them out |

If two fleets are called the same, name one with those it's in: `--covers "Example Ltd / Paris"`.

In the full window, they're under `f` too.

- **Before you save**, a sentence says what it comes to, and for how many machines.
- **New people's keys** are checked as [for a share](#share-a-machine).

### A second person

If your fleet asks for [a second person](/docs/fleets#a-second-person), a large change is only
proposed: `hawk` says so, and nothing is different until somebody else agrees.

`hawk proposals` lists what waits, each with its number, and what it would let whom do.
`hawk agree 12` agrees to one, and `hawk refuse 12` turns it down or takes your own back. Both show
it and ask first. In the full window they're at the top of `f`: `Enter` on one, then `a` or `d`.

To ask for a second person from ten machines on, or for the owner to wait three days:

```
hawk fleet second-person "Example Ltd" --from 10 --alone-after 3d
```

`--off` ends it, which takes a second person itself.

## A terminal on a machine

```
hawk shell office
```

The name can be just its start, if no other machine's starts the same. Everything you type
goes to the machine, `Ctrl+C` too, except **`F12`**: it leaves the terminal and lets it run on
there. Run the same command again, or open the machine's **Terminal** in the dashboard or the
app, and it's back with its recent output. `exit` ends it.

If the connection drops, `hawk` waits and goes back to the same terminal once it can. What you
type meanwhile isn't sent.

It opens as whoever is signed in there. If nobody is, and you may use several accounts, it
asks which. To choose:

| | |
|---|---|
| `--as kim` | As the account `kim`. `--as system` is SYSTEM on Windows and root on Linux |
| `--shell NAME` | Another shell than the machine's usual one |
| `--new` | A new one, even if you left one there |

What's allowed is the same as [in the dashboard](/docs/using#terminal).

## Run a script

```
hawk run office clean-up.ps1
hawk run web-1 web-2 update.sh
hawk run --tag server -c "df -h /"
```

The machines come first and the script's file last. `-` reads the script from `hawk`'s input,
and `-c` takes it right there.

On **one machine**, what it prints comes as it's printed, and `hawk` ends with the script's exit
code. On **several**, you get it once they're done: what failed first, and machines that said
the same thing together.

```
== db: Exit code 2
tar: /srv: No space left on device

== web-1, web-2: Done
(on web-1; the others differ only in names and numbers)
Updated 14 packages in 3.2 s

1 failed, 2 done
```

| | |
|---|---|
| `--tag server`, `--all` | The machines with that tag, or all you may run scripts on. It names them and asks first; `--yes` skips that |
| `--saved NAME` | A script you [saved](/docs/using#scripts), instead of a file. `hawk scripts` lists them |
| `--as system` | As SYSTEM on Windows and root on Linux, or as an account by its name. Otherwise as whoever is signed in |
| `--language powershell` | What it's written in: `shell`, `powershell`, `pwsh` or `cmd`. Otherwise the file's name tells, or what the machines run |
| `--minutes 30` | How long it may take on each machine: 10 unless you say |
| `--wait 1d` | Leaves it for machines that are [off](#when-a-machine-is-off), for that long at most |
| `--detach` | Ends once the machines have it, without waiting for the results. It says how to see them later |
| `--json` | The results for programs |

A script that was written on Windows runs on Linux too: how its lines end is set right on the way.

`Ctrl+C` stops the script on the machines. If the connection drops, they go on, and `hawk` picks
up where it was; it stops waiting for a machine that's gone for two minutes.

To have one run by itself, give it a [schedule](#on-a-schedule).

### When a machine is off

It doesn't get the script, and counts as failed. Unless you add `--wait`:

```
hawk run --tag server --wait 1d update.sh
```

The machines that are on run it now. For the others it [waits on your
relay](/docs/using#when-a-machine-is-off), which can't read it, and runs once they're back: within a
day here, and `1w` at most. In the full window, `s` says which of the machines are off, and `Tab`
chooses whether they get it later.

### What ran before

`hawk runs` lists what you ran, from the dashboard and the app too, and what still waits:

```
RUN                NAME            SENT              MACHINES    RESULT
3f2a91c0           update.sh       14:02             4 machines  1 waiting, 3 done
9b1e-202703010300  Nightly backup  03:00             3 machines  1 failed, 2 done
c04d77aa           df -h /         2027-02-28 21:03  web-1       Done
```

| | |
|---|---|
| `hawk runs show update.sh` | What it printed on each machine: the newest of that name, or one by its id. Without either, the newest of all |
| `hawk runs stop update.sh` | Stops it where it runs, and takes it back where it waits |
| `hawk runs remove update.sh` | Deletes your relay's [copy of the results](/docs/using#when-a-machine-is-off). The machines keep theirs |

Each machine leaves its results on your relay once its script is over. So what still runs isn't
listed, unless you add `--ask`: the machines that are on then say what they ran themselves. That can
take a code from your authenticator app. `hawk runs show` follows one that's still running, and
`Ctrl+C` leaves it running.

In the full window, `h` has the same. `Enter` opens one, `d` takes it back or deletes the copy, and
`m` asks the machines.

![What was sent before: a script that still waits for one of its four machines, and under it the earlier ones, with how they went](images/hawk-history.png)

### On a schedule

```
hawk schedule new web-1 web-2 db backup.sh --every day --at 03:00
hawk schedule new --tag server update.sh --every mon,thu --at 04:30 --as system
```

The machines keep the schedule and run the script themselves, by their own clocks, also while
you're signed out or your relay is down. So they have to be **on** when you make, change or remove
one, and you need [*Schedules*](/docs/using#on-a-schedule) on them.

| `--every` | Runs |
|---|---|
| `day`, `weekday` | Every day, or Monday to Friday |
| `mon,thu` | On those days of the week |
| `month` | Once a month: on the first, or with `--day 15` on that day. In a month that's shorter, on its last |
| `hour`, `6h` | Every hour, or every 2, 3, 4, 6, 8 or 12, counted from midnight. `--at :30` is the minute |

It's at 03:00 unless you add `--at`. A turn that comes while a machine is off runs once it's back;
`--skip-missed` leaves it out. What to run, on which machines and as whom is said as for
[`hawk run`](#run-a-script).

`hawk schedules` lists them, also those made in the dashboard or the app:

```
SCHEDULE  NAME            WHEN                            MACHINES      NEXT              LAST
1f09ce52  Nightly backup  Every day at 03:00              3 machines    2027-03-02 03:00  1 failed, 2 done
77ab03de  Renew certs     On day 1 of the month at 04:00  web-1, web-2  2027-04-01 04:00  2 done
```

| | |
|---|---|
| `hawk schedule show "Nightly backup"` | When it's next and how it went last on each machine, and its script |
| `hawk schedule change "Nightly backup" --at 04:00` | Changes that and keeps the rest. `--script FILE`, `--add` and `--drop` a machine, and everything a new one takes |
| `hawk schedule pause`, `resume` | Keeps it without running it, until you resume it |
| `hawk schedule remove` | Removes it. How it went before stays |

What it printed is with [what ran before](#what-ran-before): `hawk runs show "Nightly backup"`.

In the full window, they're behind `h` and then `s`. `n` makes one for the machines that are ticked,
and `Enter` opens one, to change, pause or remove it, or to see its last run on a machine.

![Three schedules: how often each runs, on which machines, how it went the last time, and when it's next](images/hawk-schedules.png)

## Look at a machine, and change it

What's on [a machine's page](#a-machines-page), as commands:

| Command | |
|---|---|
| `hawk show web-1` | How it's doing: processor, memory, disks, network. And what it's made of |
| `hawk processes web-1` | What runs on it. `--by memory` or `--by name` puts them in another order |
| `hawk end web-1 4242` | Ends one of them, by its number |
| `hawk programs web-1` | What's installed on it |
| `hawk activity web-1` | What happened on it, the newest first. `--last 200` goes further back. It may be off |
| `hawk settings web-1` | Its settings, by the names that `hawk set` takes, and who decides those you can't change |
| `hawk set web-1 files.enabled=off` | Changes one, or several at once |
| `hawk power web-1 restart` | Or `lock`, `sign-out`, `sleep`, `hibernate`, `shut-down` |
| `hawk update web-1` | Installs the newer Hawk it was offered, and waits until it's back with it |

You see and change what you may on that machine, as everywhere. Changes that could cost somebody
something ask first, and say what to heed.

### Alerts as commands

```
hawk way add ntfy --name Phone
hawk alert web-1 disk --under 10 --tell Phone
hawk alerts web-1
```

```
ALERT           WHEN               TELLS
offline         for 10 min         Phone
cpu             over 90% for 60 s  Phone
memory          off
disk            under 10%          Phone
temperature     off
back-to-normal  on

14:48  CPU over 90% (now 97%)
```

**`hawk alert MACHINE WHAT`** changes one of them, and the rest stays. It doesn't ask first:

| | |
|---|---|
| `cpu`, `memory`, `temperature` | `--over 90`, and `--for 5m`: for how long before you're told |
| `disk` | `--under 10`: the percentage of a drive that's free |
| `offline` | `--for 10m`, and `--back off` if you don't want to hear that it's back. The machine may be off |
| `back-to-normal` | `--on` or `--off`, for all the others |
| `without-details` | The ways that only hear that the machine needs attention |

`--tell` and `--dont-tell` choose the ways, several if you repeat them. `--off` turns an alert off and
keeps its limit; `--on`, a limit, a time or a `--tell` turns it on.

**`hawk ways`** lists your account's ways to be told. `hawk way add` takes `email`, `ntfy`, `sms`,
`discord`, `slack` or `webhook`, and asks for the address, or reads it from its input in a script.
Anyone who has that address can often use it, so leave it out of the command, which your shell
remembers. `hawk way test Phone` tries one, and `hawk way remove Phone` removes it for all machines.

## Files

Each machine has a drop folder: `Hawk` in the downloads of whoever is signed in there, unless
its [config](/docs/machine-config) says otherwise. `hawk` reaches that folder and nothing else on
the machine, as the dashboard does.

```
hawk files office
hawk send office report.pdf photos
hawk get office report.pdf --to ~/Documents
```

- **`hawk files`** lists the folder, and `--json` lists it for programs. Folders in it aren't
  listed.
- **`hawk send`** takes files, and folders with all that's in them. A file with a name that's
  there already gets another, and `hawk` says which.
- **`hawk get`** puts files in the folder you're in, or where `--to` says. It doesn't replace any
  unless you add `--force`.

Each file is checked once it's there. If the connection drops, `hawk` waits up to two minutes and
goes on where it was. If you stop a `send`, sending the same file again goes on from there, for
about a week; a `get` starts over.

With `--as kim` it's the folder of the account `kim`, if you may.

## The relay

```
hawk relay
hawk relay approve sam@example.com
hawk relay set keeping.activity 365
```

If your account has [a part in running the relay](/docs/accounts#who-runs-the-relay), this does from your
own computer what [`hawk-relay`](/docs/relay#manage-it-from-the-terminal) does on the relay's. `hawk relay`
alone has it all on one screen, as `m` does in the full window:

![The relay's accounts, and the keys to change one](images/hawk-relay.png)

- **You see the tabs your account may see**, and the keys at the bottom are what you may do on each.
  An account that may do more than yours can't be changed from here.
- **Everything asks first**, and with two-factor it takes a fresh code when your last one is too old.
- **The commands are the same** as `hawk-relay`'s: `status`, `users`, `machines`, `activity`, `invite`,
  `asking`, `approve` and the [others](/docs/relay#manage-it-from-the-terminal). Those that list
  something take `--json`. Commands don't ask first.
- **A backup** is taken on the relay and stays there. From here, one can be taken an hour after the
  last one. Updating the relay is done on its own computer.

## In scripts

Every command that lists or shows something takes `--json`, which prints it for programs:

```
hawk machines --json | jq -r '.[] | select(.online | not) | .name'
hawk show web-1 --json | jq '.numbers.volumes[] | select(.free < 10e9)'
hawk access web-1 --json | jq -r '.shares[].email'
```

Sizes are in bytes, times in Unix seconds, and processor and graphics load in percent. What isn't
known is `null`.

- **A command that did what it says ends with 0**, and any other with something else. `hawk run` fails
  unless it went well on every machine, and `hawk shell` ends with the exit code of the shell.
- **What's asked before a change is skipped with `--yes`.** Without it, and with nobody to ask, nothing
  is changed.
- **With two-factor, changes take a fresh code**, which only a person can enter: a script can look at
  everything, and make changes for as long as your last code counts.
- What's for people, such as "Saved.", goes to standard error.
- `hawk login` takes the password from its input when that isn't a terminal. `hawk shell` needs a
  terminal itself.
- **In Windows PowerShell**, accents get lost between programs until you say that it's UTF-8:
  `[Console]::OutputEncoding = $OutputEncoding = [Text.UTF8Encoding]::new()`.
