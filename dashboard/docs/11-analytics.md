# Analytics

A machine's page shows its health: what it's busy with, how full it is, and
what's running. **Analytics** opens all its charts, **All** its processes, and
**Hardware and programs** [what's in it](#whats-in-a-machine). They work without
watching the screen.

## All your machines at once

**Overview**, under *Machines*, shows every machine together:

![The overview: totals, a lane of charts for each machine, and their disks](images/overview.png)

- **Totals** of the machines online now: average CPU and which is busiest,
  memory, storage and which disk is fullest, and network traffic.
- **A lane for each machine**, with CPU, memory and network on the same
  stretch of time, from the last five minutes to ninety days. Point at any
  chart, or use the arrow keys, and every lane shows its numbers at that
  moment. All the network charts have one scale, so a busy machine looks
  busy. A gap is a time the machine was off.
- **Every disk**, the fullest first.

On a phone each machine's charts are under its name.

The numbers come from each machine while the page is open, end to end
encrypted as on its own page: the relay passes them on and can't
read them. This starts no screen capture, and doesn't count as watching the
machine. A machine shared with you shows its numbers if its owner ticked
**Numbers**, and its owner sees in the activity log that you looked. It needs
a relay as new as the dashboard; the machines need no update.

## What's measured

| | |
|---|---|
| **CPU** | Total load, and each logical processor's |
| **Memory** | In use, of the total; committed memory, of its limit |
| **GPU** | Each graphics card's load (its busiest engine, as Task Manager shows it) and dedicated memory |
| **Network** | Received and sent, all adapters together, and which adapters are up |
| **Disks** | Read and write throughput, and each drive's space |
| **Temperatures** | The CPU's and each graphics card's, where the machine can read them |
| **Processes** | Every process: name, PID, user, CPU, memory, threads |

GPU numbers come from Windows' own counters, so they work with any
graphics card and no vendor software.

On a [Linux machine](/docs/machine#linux-machines), `hawk-agent` reads them
from the kernel. Graphics cards show there if their driver says how busy they
are, which AMD's does; the kernel's own threads aren't listed. How long it keeps
them is in its [config file](/docs/machine-config#metrics), as on Windows.

## What's in a machine

**Hardware and programs**, on its page, lists what a machine is made of (maker and model,
processor, memory, graphics cards, disks, firmware) and the programs
installed on it, with their version, size and when they were installed:

![A machine's inventory: its hardware, and a list of installed programs](images/inventory.png)

- **Windows:** what *Installed apps* in its settings shows, for the computer and
  for whoever is signed in. Apps from the Microsoft Store aren't in it yet.
- **Linux:** the packages of pacman, apt or rpm, and Flatpak apps. Those only
  there because another needs them are hidden until you tick them, where pacman
  or apt says so.
- **Save as CSV** puts the programs on show in a file for a spreadsheet.

The machine reads all this when you open it, and sends it to you
encrypted. The relay can't read it, and it isn't kept anywhere. Whoever may
see a machine's analytics may see this too.

## Temperatures

Shown where the machine has a sensor Windows can read without extra
software, and as *unavailable* otherwise:

- **CPU**: the hottest of the machine's ACPI thermal zones, the sensor
  Windows reads for its own cooling. On many laptops it follows the CPU;
  on some PCs it's the board's, and many desktops have none at all. A zone
  reading under 20 °C, or one that hasn't moved at all in ten minutes, is
  taken for the fixed number some PCs report instead and shown as
  *unavailable*. The package temperature a tool like HWiNFO shows needs a
  kernel driver, which Hawk doesn't install.
- **Graphics cards**: what Task Manager shows, from the graphics driver
  (Windows 10 1803 and later), for any vendor. For an NVIDIA card whose
  driver doesn't give it there, from NVIDIA's own library, if the driver
  installed it.

Temperatures are in the live numbers only, not in the history. A machine
older than this dashboard sends none.

## Time ranges

**Live** shows the last five minutes, updated every second. **1 h**,
**24 h** and **7 d** show the machine's history, averaged into a few
hundred points; ranges longer than the machine keeps
([`history_days`](/docs/machine-config#metrics)) aren't offered. Gaps are
times the machine was off.

Above the charts, **sparklines** show each number over the last few
minutes. Your browser keeps
them, for the machines you've watched since the page opened; hovering or a
screen reader gives the current, lowest and highest values.

## Ending a process

In the list of processes, **End** stops a process, as Task Manager's
**End task** does: anything unsaved in it is lost. On Linux the process is
asked to end (`SIGTERM`), and may take a moment to. It asks you first,
naming the process and its PID.

- **Who:** the owner, and those with *End processes* (and *Processes*, to see
  the list). It needs a fresh code from your
  authenticator, as power actions do; the relay won't pass it on
  otherwise, and the machine checks again.
- **What:** *End processes* covers those of the accounts
  it's ticked for, the signed-in user's for one. *End any process*, which the owner has, covers any account, services
  included.
- **Never:** Windows' own (System, `csrss`, `wininit`, `smss`, `lsass`,
  `services`, `winlogon`, `svchost`, `dwm`, `fontdrvhost` and the like:
  ending a service host can make Windows restart), anything Windows marks critical or
  protects, and Hawk's own agent and capture helper: ending those would
  stop the machine or cut you off. The machine says why it refused.
- **The right one:** the machine finds it by PID and the time it started,
  so a process that ended and whose PID went to a new one is never the one
  stopped.

Each one is in the [activity log](/docs/accounts#activity), as **Ended a
process**. The relay can't see which process: the request is end-to-end
encrypted like the rest.

## Alerts

A machine can tell you when it's busy, full, hot or gone, whether or not
anyone is looking. That takes two steps.

**1. Say how to tell you**, under **Alerts** in **Settings**:

| | What it needs |
|---|---|
| **Email** | A server that [sends email](/docs/relay#email). It goes to your account's own address. |
| **ntfy** | The address of a topic, for [ntfy](https://ntfy.sh)'s app on your phone. Whoever knows the topic can read it: choose a name nobody would guess. |
| **An Android phone** | Hawk's app on it, [set there](#on-an-android-phone). No other service is involved. |
| **Text message** | A server that [sends them](/docs/relay#text-messages). Give your number with its country, like `+33 6 12 34 56 78`, then type in the code it's sent. |
| **Discord**, **Slack** | The address of a webhook, made in the channel's or the app's settings. |
| **Webhook** | Any `https://` address. It gets a `POST` with JSON, below. |

<img src="images/alert-ways.png" alt="Ways to be told in Settings: email, ntfy, a Discord channel, and a phone number waiting for the code it was sent" />

**Send a test** tells you at once whether it works.

**2. Say what's worth telling**, in the machine's **Settings**: press **Change** beside
**Tell me when**, which lists what's told now:

<img src="images/alerts.png" alt="A machine's alerts: offline for five minutes tells the phone, so does the processor over 90% for a minute, a full drive tells everyone, and what happened lately" />

- **Offline** for a number of minutes. The server notices this one, so it can
  be set while the machine is off;
- **CPU**, **Memory** or **Temperature** (CPU or any graphics card) over a
  limit for a number of seconds;
- **A drive's free space** under a percentage.

Each one goes by the ways you tick, and the page lists the last hundred things
that happened. Only the machine's owner has it. The machine has to be up
to date, and online to change anything but **Offline**. One that loses its
connection keeps the last twenty alerts and sends them once it's back.

An alert is over once the number is back past the line by a margin (10 points
of CPU, 5 of memory, 2 of free space, 5 °C) for 10 seconds, so a number
hovering at the line doesn't keep telling you. Near the ends of the scale the
margin stops at 0% or 100%: CPU over 1% is over at 0%, free space under 99% at
100% free. You're told that too, unless you turn it off. At most 40 messages
an hour go out for one account, and at most 20 text messages a day.

From a terminal, or for many machines at once in a script, there's
[`hawk alert`](/docs/hawk#alerts-as-commands).

**Who reads them:** unlike the numbers themselves, an alert isn't end-to-end
encrypted. The relay passes it on, and so does the service you chose. Tick a
way under **Without details** and it only says that the machine needs
attention, and the relay isn't told more either. **Offline** is always said
in full: the relay knows that anyway.

A webhook gets this, `event` being `alert`, `over` or `test`:

```json
{
  "event": "alert",
  "machine": { "id": "…", "name": "Build server" },
  "message": "Build server: / has 6% free (under 10%)",
  "details": "/ has 6% free (under 10%)",
  "at": "2026-12-27T09:12:00Z"
}
```

`machine` is null for a test, `details` without details. Redirects aren't
followed, and an address that doesn't answer is tried twice more within
minutes.

### On an Android phone

In the app, open **Settings**, then **Alerts**, and press **Tell this phone**.
It's then one of your ways to be told, to tick in each machine's
**Alerts**, and it hears from your relay with the app closed and after a restart too.

<img src="images/phone-alerts.png" width="300" alt="The app's alert settings on a phone that's being told, with a button to let it run in the background" />

- The app keeps a small connection to your relay for that. Android shows a
  quiet notification meanwhile, which you can hide in the phone's settings
  without losing the alerts.
- Press **Allow it** to let Hawk run in the background. Otherwise Android may
  hold alerts back while the phone lies still.
- What comes while the phone has no network waits on the relay: the last
  twenty, for a week.
- **Remove**, there or in the dashboard, ends it. So does logging out.

### In the browser

**Set up**, at the bottom of a machine's **Alerts**, has your browser warn you as well, on
the page. On a machine shared with you it's **Alerts** on its page. The same
rules can be set there:

- **CPU** over a percentage for a number of seconds;
- **Memory** over a percentage;
- **A drive's free space** under a percentage;
- **Temperature** (CPU or any graphics card) over a number of degrees;
- **Offline** for a number of seconds.

What fires shows as a badge on the machine and a short message in the
corner, and with **Also as browser notifications** ticked (your browser
asks once), as a notification. An alert clears once the number is back
past the line by a margin (10 points of CPU, 5 of memory, 2 of free space,
5 °C) for 10 seconds, so a number hovering at the line doesn't keep
warning. Near the ends of the scale the margin stops at 0% or 100%: CPU
over 1% clears at 0%, free space under 99% at 100% free.

These are checked **by your browser, while the dashboard is open**: the
numbers are end-to-end encrypted, so the relay can't watch them for you.
CPU, memory, disk and temperature are checked while you're connected to
the machine; offline, for every machine in your list. They're kept in this
browser, per machine, not on the machine or the relay: each person sets
their own.

## Privacy

The machine samples itself and keeps the history on its own disk. When you
open the page, your browser asks the machine for it over the same
end-to-end encrypted session as the screen: the relay passes it on without
being able to read it, and stores none of it.

## Who can see it

- **The owner**, always.
- **Someone you share it with**, as far as you ticked it: numbers, history,
  processes, hardware, installed programs and alerts each have their own (see
  [Sharing](/docs/sharing)). The machine checks your signature on that, so
  the relay can't grant it.
- Nobody, with `enabled = false` in the machine's
  [config file](/docs/machine-config#metrics).

The process list shows what's running on the machine, which says a lot
about what someone is doing on it: share it with that in mind.
