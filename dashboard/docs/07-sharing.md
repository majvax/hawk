# Sharing

Every machine has exactly one owner. The owner can share it with other
accounts on the same relay from the machine's **Sharing** tab. The other
person needs an account (the admin invites them) and must have signed in
at least once.

## What they may do

Tick what they may do, or press a ready-made set to start from:

![Sharing a machine: who has it already, and the form with the sets and a tick for each thing](images/sharing.png)

| Set | What's in it |
|---|---|
| **View only** | The screen and its sound, and reading the clipboard |
| **Can control** | That, the mouse and keyboard, pasting, files, power, and reading its config |
| **Terminal only** | Terminals and scripts as the signed-in user, and the drop folder. No video at all, so it works over a slow connection |
| **Health only** | Its [numbers, processes, hardware and programs](/docs/analytics), and its alerts |
| **Technician** | All of these, schedules, ending processes, changing alerts, updating and renaming |
| **Administrators** | Everything, with whatever a later Hawk adds |

Each thing has its own tick, so someone can restart a machine without seeing
its screen, or get files without sending any. Some bring another along: *Mouse and
keyboard* ticks *Watch the screen*.

### As whom

A terminal, a script and a drop folder are always those of one of the machine's own
accounts. So those ticks are there once for each account they may use, and so is ending
processes:

| As | What it is |
|---|---|
| **The signed-in user** | Whoever is at the computer. With nobody there, nothing opens |
| **An account by its name** | Only that one, signed in or not. Type it, `web` or `CORP\kim`, and press **Add** |
| **Any account** | Every person's account on that machine |
| **System** | SYSTEM on Windows, root on Linux, where the [config file](/docs/machine-config#shell) allows it. Not for files |

![Ticks for each account: Terminal and Get files as web, and nothing as the signed-in user, any account or System](images/sharing-accounts.png)

- **No password is asked for.** Give somebody an account by its name, and they have all
  that account can reach.
- **For a server**, name an account: nobody is signed in there.
- **For one job only**, make an account on the machine that can do just that, and share as
  only that one. Without *Mouse and keyboard*, they reach nobody else's files.
- **System is never reached by a name.** *Any account* doesn't include it either, nor the
  accounts of services.
- **On Linux, an account that has `sudo` without a password is as good as root.** On
  Windows, an administrator's terminal opens without administrator rights.
- **The machine's log says which account** was used, and by whom.

Good to know before you tick:

- **Mouse and keyboard is nearly everything** the signed-in user can do, their
  files and a terminal included, even with those unticked.
- **System can't be fully taken back.** Someone who had a terminal or scripts as
  System (root on Linux) could have left themselves another way in.
- **The machine has the last word.** Files, terminals and the rest also have to be
  allowed by its [config file](/docs/machine-config). What it has turned off stays
  off, whatever is ticked.

A machine's owner has everything. Only they can share it, and remove it.

## For how long

These combine freely:

- **Until:** from 30 minutes to a week, or until a date and time.
  When it runs out, the share ends and a live viewer is cut off. **+1 h**
  extends it.
- **Start later:** the share starts at a chosen time, e.g. tomorrow 9:00 for
  2 hours.
- **One visit only:** the share is used up when the person leaves for more than a
  minute. It can't run scripts, and leaves no terminal running.

**Change** opens a share in the form again; sharing with the same person anew
replaces the old terms. Changing or ending a share applies at once, even to
someone watching right now.

## Checking who you share with

Your machines are in your **fleet**. It has a list of changes: each machine you
add, each share, and each one you take back. Your browser signs every change with
your identity key, and the machines read the list and check the signatures
themselves. So the relay alone can't add anyone to your machine.

The first time you share with someone, your browser remembers their key
and shows its **fingerprint**. Compare it with the one in their
**Settings** (over the phone, say) to be sure it's them. If their key ever
changes, your browser refuses to share until you confirm the new one with
them. That happens if they lose their account and the admin makes a new
one, but it could also mean someone is in between.

The other way round works the same: the first time someone shares a
machine with you, your browser remembers the owner's key, and warns you
if it changes. It also remembers how long the list was, so a relay can't show it
an older one.
