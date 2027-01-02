# Using a machine

**Machines** shows your machines and the ones shared with you, online or not. The switch
beside the title chooses how, and your browser remembers it:

- **Overview**: [all of them at once](/docs/analytics#all-your-machines-at-once), with their
  charts and disks.
- **List**: a line for each, grouped by fleet, by tag or not at all.

![The list of machines grouped by tag, each with its processor and memory, and buttons for a terminal and to connect](images/machine-list.png)

**Connect** opens a machine's screen, and **Terminal** a shell on it. Press its name
for [its page](#a-machines-page).

## Finding one among many

**Find a machine** looks for words in names, owners and tags. The buttons beside it narrow
the machines down, in the overview and the list alike:

- **Needs attention**: those with an alert from this browser, with a change that
  [waits](/docs/machine-config#new-access), or that aren't in your fleet yet;
- **Offline**;
- each of your **tags**. Press another to narrow it further.

**Show all** brings back the rest.

Give a machine **tags** on its page, with **+ Tag**: up to 12, and pressing one takes it
off. They're your own, on shared machines too: the owner and the others it's shared with
don't see them. The relay keeps them next to the machine's name, so whoever runs it can
read both.

## A machine's page

![A machine's page: buttons to connect, open a terminal, see its files or its power menu, then its numbers, its busiest processes and what it is](images/machine-page.png)

At the top, **Connect**, **Terminal** and **Files** [open it](#watching-and-control), and
**Power** [restarts it and the like](#power). Below:

| Tab | What's there | Who gets it |
|---|---|---|
| **Overview** | Its numbers, busiest processes, hardware and [analytics](/docs/analytics) | Everyone, with the parts of its health they may see |
| **Access** | Who may use it, and [sharing it](/docs/sharing) | Who may see who has access, or share it |
| **Settings** | What it [allows and who decides](/docs/machine-config#from-the-dashboard), its [alerts](/docs/analytics#alerts), its name, and removing it | Who may see or change one of them |
| **Activity** | What was done on it | Everyone: their own, or everybody's for who may see it |

A machine's owner has all of them. On another, it's what's ticked in your
[share](/docs/sharing) and your [groups](/docs/fleets).

Looking at the page isn't watching: the machine captures nothing, and nobody is told that
you're connected. Its activity still says you looked. If your share is for one visit, the
page asks before it uses it up.

The connection to each machine is encrypted end to end before anything
shows. If it can't be secured, the dashboard says why.

## Watching and control

**Connect** starts the screen, with the window to itself under one bar. **Screen**,
**Terminal**, **Files** and **Analytics**, in the bar, show or hide each part: one of the
last three goes beside the screen. Drag the line between them to share the width.

![A machine that's open: one bar, its screen on the left and a terminal on the right](images/live-view.png)

- **A terminal or files alone** need no screen. Open the machine with **Terminal** or
  **Files**, or turn **Screen** off: the machine then stops capturing for you, and no
  picture is sent. Turn it on at any time, and your terminals go on.
- **On a phone** one part shows at a time, and the machine sends no picture while it isn't the
  screen.
- **Disconnect** ends it. In the dashboard, the arrow beside the machine's name goes back to its
  page and leaves it open; in the app, it disconnects.

To use the mouse and keyboard, **click the screen** or press **Control**. Click outside it, or
press **Control** again, to take them back. If the button says **Take control**, it first asks
for a code from your authenticator (see
[two-factor](/docs/accounts#confirming-sensitive-actions)).

- **Keys are sent as physical keys.** The machine applies its own
  keyboard layout, as if a keyboard were plugged into it.
- **Full screen** takes the whole display, with whatever is open, and also captures the shortcuts the browser normally keeps,
  such as `Alt+Tab`, `Ctrl+W` and `Esc`, in Chromium-based browsers
  (Chrome, Edge). **Hold `Esc`** to leave full screen.
- **`Ctrl+Alt+Del` stays on your computer.** To press it on the machine,
  choose **Send Ctrl+Alt+Del** under **More ▾**, or press
  `Ctrl+Alt+End` on the screen, as in Remote Desktop. See
  [Ctrl+Alt+Del](#ctrl-alt-del).
- Your own mouse pointer stands in for the machine's. People only
  watching see no pointer.
- On a phone or tablet, see [Phones and tablets](#phones-and-tablets).

If your connection drops, the dashboard reconnects on its own and the
view picks up where it was.

## Phones and tablets

On a touchscreen, a row of buttons under the screen sets how your fingers
drive the machine. Your choice is remembered in this browser.

**Trackpad** (the default on a phone) uses the screen like a laptop's
touchpad, and draws the machine's pointer over the picture:

- **Drag** to move the pointer. A quick flick takes it further.
- **Tap** to click where the pointer is.
- **Tap with two fingers** to right-click.
- **Hold**, then drag, to drag (select text, move a window).
- **Drag two fingers** to scroll.

**Touch** (the default on a tablet) clicks where you touch:

- **Tap** to click there, **drag** to drag.
- **Hold** to right-click.
- **Drag two fingers** to scroll.

**Pinch** to zoom into the picture. It only zooms your view, not the
machine's screen, and taps still land where you see them. In trackpad mode
the picture follows the pointer to the edges. **Fit**, or a double tap
with two fingers, zooms back out. People watching only can zoom too.

**Keyboard** brings up your phone's keyboard, and adds a row of the keys
it lacks: `Esc`, `Tab`, the arrows, and `Ctrl`, `Alt`, `Shift` and `Win`.
A modifier stays held for the next key you press, from the row or the
keyboard: `Ctrl` then `c` is `Ctrl+C`. Tap a modifier twice to press it
on its own, such as `Win` to open Start.

What you type arrives as the characters themselves, accents, emoji and
other scripts included, whatever keyboard layout the machine uses. Enter,
Backspace and the extra keys are real key presses, and a shortcut made with
a held modifier is pressed with whichever key types that letter on the
machine: `Ctrl` then `a` is `Ctrl+A` on an AZERTY machine too.

A machine older than this dashboard only takes keys: there, typed text and
shortcuts are sent as the keys that type them on a US keyboard, and
characters no US key types are left out. Update the machine to fix that.


**Stats over the picture**, under **More ▾**, lays the stream's numbers over the top-left
corner of the picture, each over the last second:

- **Video**: what the picture costs your connection.
- **Quality**: the stream's preset and the bitrate the machine encodes
  at; on *Auto*, its current target. *N/A* from a machine older than
  this dashboard.
- **Frames/s**: frames that arrived, came out of the decoder, and were
  shown. **Lost/s**: decoded but never shown (*dropped*), or thrown away
  before decoding because they piled up (*skipped*); the picture then
  waits for the next keyframe.
- **Waiting**: frames still being decrypted, and inside the decoder.
- **Decode**: how long the decoder takes per frame. On the fallback that
  Firefox for Android uses, the browser doesn't say, so **Behind** shows
  how far its playback runs behind what has arrived instead. Anything a
  decoder can't measure shows as *N/A*.
- **Round trip**: to the machine and back, through the relay. A machine
  older than this dashboard can't answer, and shows *N/A*.
- **Sound**: how much sound is queued ahead of what you hear.

The overlay doesn't take clicks, so you can control the machine through
it. It's remembered in this browser.

## Displays

When the machine has more than one screen, the menu above the picture draws
them to scale, where they sit on its desktop. With the mouse and keyboard,
click one to see it, or **All displays** to see them in one picture. The
picture changes without reconnecting.

- Everyone watching shares one picture, so the choice is for all of them,
  and lasts until the stream stops. It starts on the primary display.
- The pointer goes to the screen you're looking at. If somebody switches
  while you're clicking, a click meant for the screen before is dropped.
- Plugging a screen in, moving it or changing its resolution updates the
  layout and the picture. If the screen shown is unplugged, the primary one
  stands in until it's back.
- The owner can keep the others private with `displays.shareable` in the
  machine's [config](/docs/machine-config#displays).

A rotated screen is shown upright, as its owner sees it.

**All displays** shows the machine's whole desktop, with black where there's
no screen. It shares one stream's bitrate, so text is softer than on one
screen. A desktop larger than 4096 pixels either way, or than 4096 × 2160 in
all, is scaled down to fit; so is a single screen that large.

## Quality

**Quality**, under **More ▾**, picks how the picture is
encoded, for those with the mouse and keyboard (no code needed: it changes nothing
but the picture). Everyone watching shares one stream, so the choice is for
all of them, and lasts until the stream stops; then the machine's own
default (`stream.quality` in its
[config](/docs/machine-config#stream-quality)) applies again.

- **Auto** follows the connection: the relay watches how long the
  machine's frames take to reach it and how many are waiting for each
  viewer, cuts the bitrate by 30% when frames pile up, and raises it
  slowly (0.3 Mb/s a second) once things have been clear for a few
  seconds and the picture is using what it has. With several viewers, the
  slowest one sets the pace. Between 0.5 and 12 Mb/s.
- **Low** (1 Mb/s, 30 fps), **Balanced** (4 Mb/s), **High** (8 Mb/s) and
  **Max** (16 Mb/s) hold one bitrate whatever the connection does.

A new bitrate takes effect at once; a new frame rate (to or from Low)
starts the machine's encoder over, so the picture may hitch once.
The others don't get the menu, but see the preset in **Stats**.

## Sound

What the machine plays comes with the picture, from its default output
device, on the lock screen and the sign-in screen too. **Sound on / Sound
off** in the bar mutes it on your side, and is remembered in this
browser. If it says **Click for sound**, your browser is holding the sound
back until you click the page. **No sound** means that the machine doesn't
send any: it's turned off there or by its [fleet](/docs/fleets#settings), or
it's a Linux machine.

Picture and sound each play as soon as they arrive, which is what
controlling the machine wants, so they can be a little apart. For
watching something, turn on **Sync to sound** under **More ▾**: the
sound gets a slightly deeper buffer and the picture waits for it, at the
cost of a little delay. It's remembered in this browser.

**More ▾** also lists the machine's output devices. If you may hear it,
you can choose which one, after confirming it's you;
the picture pauses for a moment while the machine switches. It changes
what everyone watching hears, and goes back to the default when the
stream stops.

Sound needs a browser that can decode it (Chrome, Edge, Firefox, on a
phone too, recent Safari). Where it can't, the button doesn't show, and the
picture plays as before. The machine's owner can turn sound off in the
[config file](/docs/machine-config#audio).

## Signing in remotely

When nobody is signed in, after a restart, a crash or a sign-out, the
screen shows the Windows sign-in screen. Click it and type the password
as you would at the PC. When the session opens, the view follows it.

If the PC asks for `Ctrl+Alt+Del` before signing in, press the
**Send Ctrl+Alt+Del** under **More ▾** (or `Ctrl+Alt+End`): the
machine has Windows press it, and the password box comes up. Leave that
requirement on: it protects against fake sign-in screens.

## Ctrl+Alt+Del

**Send Ctrl+Alt+Del** under **More ▾** (needs control, like the mouse and
keyboard) has Windows press `Ctrl+Alt+Del` on the machine, the way the
real keyboard would: the password box at a sign-in screen that asks for
it, or the security options (Lock, Switch user, Sign out, Task Manager)
while someone is signed in. With the screen clicked, `Ctrl+Alt+End` does
the same. A message over the screen says whether it was pressed.

Windows only lets a service press it when its policy allows that, and
`hawk-setup install agent` turns it on. If the message says the machine
doesn't allow it, see
[troubleshooting](/docs/troubleshooting#ctrl-alt-del-does-nothing). A
machine older than this dashboard has no button until it's updated.

## Power

Under **Power** on the machine's page, or **More ▾** once it's open (needs a permission
for each, and a fresh code):

![The Power part of the More menu, from Send Ctrl+Alt+Del to Shut down, asking for a second click on Sleep](images/power-menu.png)

- **Lock** puts the sign-in screen up. The session and its apps wait
  behind it.
- **Sign out** ends the session that's signed in.
- **Sleep** and **Hibernate** keep every app open. The PC then can't be
  reached until someone wakes it: Hawk can't do that yet, so use them only
  if somebody can get to it, or it wakes on its own. Each is shown only if
  the PC can do it. Many recent laptops have no Sleep to be put in, and
  hibernation is often off (`powercfg /hibernate on` turns it on).
- **Restart** restarts the machine. It shows as **Restarting** until it's
  back, then the view comes back by itself at the sign-in screen.
- **Shut down** turns it off. It stays off until someone turns it on.

Sign out, Restart and Shut down close every app, **saved or not**, so
they ask for a second click, as Sleep and Hibernate do. They go ahead even
if a program asks to wait. A machine older than this dashboard has no Power
menu until it's updated.

**On Linux**, all of it takes `hawk-agent` [installed as a
service](/docs/machine#linux-machines). **Lock** asks the desktop to lock.
GNOME and KDE do. Hyprland and Sway need a program that listens, such as
`hypridle` or `swayidle`; without one, nothing happens, so look at the screen
after the first time. Hibernate is there only if the computer is set up for
it, with enough swap.

## Clipboard

Under **More ▾**, while the screen shows:

- **Paste my clipboard to the machine** sends text or a picture from your
  computer to the machine's clipboard (needs *Paste into it*). Then press `Ctrl+V`
  on the machine. If your browser won't hand over your clipboard, a box
  appears to paste the text into.
- **Copy the machine's clipboard to mine** reads it onto your computer:
  its text, or the picture on it.

`Ctrl+V` on the screen does both at once: what's on your clipboard goes
to the machine's, then the machine pastes it. A picture takes a moment to
get there, and the machine pastes once it has; one too large isn't pasted,
and a note over the screen says why.

Pictures go as PNG, up to 8 MB and 8K pixels; larger ones are skipped,
never cut. When your clipboard (or the machine's) holds text as well as a
picture, the text goes. Some browsers handle pictures only partly:

- **Firefox** before version 127 can't put a picture on your clipboard:
  the picture shows over the screen instead, to right-click and copy, or
  save.
- A browser that won't hand the page pictures from your clipboard still
  sends one with `Ctrl+V` on the screen.

What's allowed depends on the machine's
[config file](/docs/machine-config#clipboard).

## Files

**Drop files on the screen** and they go where you let go, as if you'd
dragged them on the machine itself: onto its desktop, into an open folder, or
to a program that takes files. The machine's pointer follows yours while you
drag. This needs control, on a Windows machine and a dashboard new enough for
it. On [Linux](/docs/machine#files) they go to the drop folder.

**Send files** beside the machine's files, or dropping them there, puts them in the
machine's drop folder (`Hawk` in the signed-in user's downloads, unless the config
says otherwise). It also lists what's in that folder, to download. If you may use
other accounts, **Whose files** chooses whose folder it is. For an account you use with its
password, choose **Another account, with its password…**

![A machine's files: two dropped where they were let go, the same two kept in the drop folder because what was there takes no files, and the folder's files to download](images/files.png)

- Files dropped on the screen stay in the drop folder, and you're told, if
  what's there takes none, if another window or folder is there by the time
  they've arrived, or if your connection dropped meanwhile. That's also where
  they go without *Drop files on the screen*.
- **Whole folders** can be dropped too. They arrive under their name, with
  everything in them, once all of it is there. One that stays in the drop folder
  isn't listed, and can't be downloaded.
- A program run as administrator takes no files that way, as when you drag
  from Explorer.
- Dropped onto another drive, they're copied: the drop folder keeps its own.

- A file whose name is taken becomes `name (1).ext`.
- If a transfer is cut off, send or download the same file again and it
  picks up where it stopped.
- Every file is checked with SHA-256 at the end.

File transfer is off unless the machine's
[config file](/docs/machine-config#files) turns it on.

## Terminal

A shell on the machine, running as the signed-in user, with no video at
all: it works over a slow connection. **New shell** opens one; each is a
tab. The arrow beside it chooses which shell (on Windows, in 64 or 32 bits), and
this browser remembers it for each machine.

It also chooses **as whom**: the signed-in user, or another of the machine's accounts, if
you own the machine or its owner [ticked that for you](/docs/sharing#as-whom). No password
is asked for. Another account's shell opens with nobody signed in too, so that's the one
for a server. Its tab says whose it is.

If you may use [any account with its password](/docs/sharing#with-its-password), type its
name and password there, and press **Sign in**.

![The menu of New shell on a server: which shell, and as whom it runs](images/shell-accounts.png)

Shells keep running when you leave or the connection drops, 8 hours unless
the machine's config says otherwise, so a long job or a program like Claude
Code carries on. Open the machine's **Terminal** again, on this device or
another one signed in to the same account, and they're back with their
recent output. One that's open somewhere else asks before it moves:
**Continue here**. **Close** ends a shell for good.
**Full screen** sends shortcuts like `Ctrl+W` to the shell too.

`Shift+Enter` starts a new line without running or sending what you typed,
in PowerShell and in programs like Claude Code. Command Prompt has no such
thing and ignores it.

From a terminal of your own, [`hawk shell`](/docs/hawk) opens the same ones.

Shells are off unless the machine's
[config file](/docs/machine-config#shell) turns them on. The same file can
allow them **as SYSTEM**, or as **root** on Linux, to the owner and those they ticked
it for. That works with nobody signed in and has full control of the machine. Those tabs are marked, and one never opens
without a click.

## Scripts

**Scripts**, at the top, runs one script on as many machines as you choose and
shows what came of it on one page. It's there once you have a machine you may
run scripts on. From a terminal, [`hawk run`](/docs/hawk#run-a-script) does the same.

![The Scripts page: a script and the machines it's for, and the results, with what failed first and the machines that said the same in one entry](images/scripts.png)

1. Write the script, or paste it. With both Linux and Windows machines, choose
   which **kind** it is: shell, Windows PowerShell, PowerShell 7 or Command Prompt.
2. Tick the machines. Those that can't run it say why.
3. **Run on…** lists them by name. **Try it there** sends it to one of them
   first; when you've seen how it went, **Run on the other…** does the rest.

**Results** come in as the script runs. What failed is first, then what's still
running, then what's done. Machines that said the same thing are one entry,
even if names, times and numbers in it differ; open it for the whole output of
each. You can search all of it, send it again to those that failed, or save
everything as one file.

You can leave the page, or close it: the machines go on. Each keeps its last
hundred runs, with the last 256 KB of what they printed. **Find earlier ones**
asks the machines that are online for theirs. Other people never see yours,
except a machine's owner, who sees every script run on it and can stop it.

### When a machine is off

You can tick it all the same, where it says **off, can wait**. The script then
waits for it on your relay, up to a day, 3 days or a week as you choose, and runs
once the machine is back. The others don't wait for it.

![The Scripts page with a script sent to seven machines: five are done, and two that are off haven't picked it up yet, with until when it waits for them](images/scripts-waiting.png)

- **Only that machine can read it.** Your browser encrypts it for the machine and
  signs it, so your relay can't read it, change it, send it elsewhere or have it run
  twice.
- **It checks you again when it's back.** If your share ended meanwhile, it doesn't
  run.
- **Take it back** while it hasn't been picked up. It's gone from the relay, and
  doesn't run.
- **Five can wait** for each machine from each account.
- **It also waits for somebody to sign in**, unless you chose an account under **Run it
  as**.
- One that wasn't back in time says so, and stays listed for a week.
- **Needs** a relay and machine that are up to date, and that the machine has
  connected once since. A schedule isn't left on the relay: machines have to be on
  to be given one.

**The results wait for you too.** As soon as a script ends, its machine also leaves a copy of the results on your
relay. So they're on the Scripts page of every device you sign in to, the native
app too, whether the machine is still on or not.

![The Scripts page with all seven machines offline: the results of last night's backup are there, with the two machines that ran out of space first](images/script-copies.png)

- **Only you can read them.** The machine encrypts them for the account that sent
  the script. The relay, its admin and the machine's owner can't open that copy.
- **Schedules too.** One made before your relay and machines had this keeps no
  copies until you **Change** it and save it again.
- **There's room for** the last hundred runs of each machine, and 64 MB in all
  unless your relay's admin [set it otherwise](/docs/relay#environment-variables). The oldest go
  first.
- **Remove the copy** deletes a script's results from the relay. The machines keep
  theirs.
- A machine that loses its connection sends its copy once it's back.

Good to know:

- **It gets no input.** A script that asks a question gets no answer, so use
  the options that skip them, such as `-y`. On Linux, `sudo` works only where it
  needs no password.
- **It isn't your terminal.** Your profile and aliases aren't loaded.
- **It's stopped after 10 minutes**, with everything it started, unless you
  choose another limit, up to 24 hours. **Stop** does the same.
- **One at a time** runs on each machine; five more can wait.
- **It runs as whoever is signed in**, and fails if nobody is. **Run it as** chooses
  [another account](/docs/sharing#as-whom) by its name, which needs nobody signed in. A
  machine that doesn't have it says so. Those who may can
  choose **SYSTEM**, or **root** on Linux, where the machine's
  [config file](/docs/machine-config#shell) allows shells as that. With **Another
  account, with its password…**, each machine you send the script to checks that password first.
- **With two-factor on**, you're asked for a fresh code once, as for a shell.

### Saved scripts

**Save for later**, under the form, keeps a script with its name, kind and time
limit, but not the machines. It's then under **Saved** on every device you sign
in to, and in the native app. **Use** puts it in the form, to run now or on a
schedule.

![The Saved tab: three scripts with their kind, when they were saved and their first line. One of them is in the form, ready to run on seven machines](images/saved-scripts.png)

- **Only you can read them.** They're encrypted before they leave your browser,
  names too, and nobody you share a machine with sees them. A browser that was
  signed in before Hawk had this asks for your password once.
- **Changing one changes nothing that was already sent.** A schedule keeps the
  script it was made with: change the schedule too.
- **Changed on two devices at once,** the second is told so, and can be saved as
  a new one.
- You can keep 200, 2 MB in all.

Don't write passwords into a script, saved or not: the machines it runs on keep a
copy with its output.

### On a schedule

Under **When**, choose **On a schedule** to have a script run by itself: on days of
the week, once a month, or every few hours. It takes *Schedules* on
the machine, and stops if you no longer have it.

![The Schedules tab: a backup check that runs every day at 03:00, how it last went on each machine, and when it's next. On the left, the same schedule being changed](images/schedules.png)

The machines keep the schedule and run it themselves, also while the relay is
down and you're signed out. **Schedules**, beside **Sent**, asks your online
machines for theirs: when each is next, and how it went last. **See its last run**
opens what every machine printed, as for a script you sent.

**Change** opens it in the form again. Machines you untick there lose it. One
that's off keeps what it had: change it again when it's back. **Pause** keeps the
schedule but doesn't run it, and **Remove** takes it off the machines, not what
it already printed. From a terminal, [`hawk schedule`](/docs/hawk#on-a-schedule)
does the same.

- **By each machine's own clock.** 03:00 is 03:00 where the machine is.
- **It doesn't wake a machine.** One that was off or asleep runs it once when
  it's back, however many turns it missed. Untick **If a machine is off or asleep
  then** to skip those instead.
- **It doesn't overlap itself.** A turn that comes while the last is still
  running is passed over.
- **A missed one waits until someone signs in**, unless it runs as an account you chose
  under **Run it as**.
- **You get no message when one fails.** The Schedules tab shows it.
- A machine holds up to 20 schedules, and keeps the last 30 runs of each.

### Turning scripts off

Machines need a version that runs scripts, and shells turned on.
[`[[scripts]]`](/docs/machine-config#scripts) in the config file keeps scripts off
while leaving shells on. Schedules don't run meanwhile either.

## Config

The machine's [config file](/docs/machine-config) as a form, while
connected. If you may change it, you can edit what
isn't locked or decided by its [fleet](/docs/fleets#settings), after confirming it's you, and
**Save**. The machine checks every change and says why if it refuses one. Settings marked
**after restart** wait for the machine's agent to start again; the rest apply at
once. What lets people do more, such as terminals, may only be turned on
[at the machine](/docs/machine-config#letting-people-do-more-from-afar).

## Who's watching

As the owner, or with *See who is connected*, you see live who is watching each machine.
