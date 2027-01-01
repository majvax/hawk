# Sharing

Share a machine with another account on the same relay from the machine's **Access** tab,
or several at once from the [table of people and machines](/docs/fleets#who-may-do-what).
From a terminal, it's [`hawk share`](/docs/hawk#share-a-machine).
The other person needs an account (the admin invites them) and must have signed in at
least once.

This is for one person on one machine. For a team, or many machines, make a
[group](/docs/fleets) instead. Groups that reach the machine are listed there
too.

## What they may do

Choose one of these:

![Sharing a machine: who has it already, and the form with what they may do, from Can watch to Everything](images/sharing.png)

| Choice | What's in it |
|---|---|
| **Can watch** | The screen and its sound, and reading the clipboard |
| **Can control** | That, the mouse and keyboard, pasting, files, power, and reading its config |
| **Terminal only** | Terminals and scripts as the signed-in user, and the drop folder. No video at all, so it works over a slow connection |
| **Health only** | Its [numbers, processes, hardware and programs](/docs/analytics), and its alerts |
| **Full control** | All of these, schedules, ending processes, changing alerts, updating and renaming |
| **Everything** | As any account and as System too, its settings, who else gets in, and whatever a later Hawk adds |
| **Custom** | What you tick yourself |

A machine without a screen doesn't offer the first two. What you can't choose is more than you
have yourself.

Under **Custom**, each thing has its own tick, so someone can restart a machine without seeing
its screen, or get files without sending any. Some bring another along: *Mouse and
keyboard* ticks *Watch the screen*.

**Loosen settings** is apart from *Change its config*, for turning on terminals, files and
whatever else lets people do more. The machine has to
[allow that from afar](/docs/machine-config#letting-people-do-more-from-afar) too.

### As whom

A terminal, a script and a drop folder are always those of one of the machine's own
accounts. So under **Custom** those ticks are there once for each account they may use, and so is ending
processes:

| As | What it is |
|---|---|
| **The signed-in user** | Whoever is at the computer. With nobody there, nothing opens |
| **An account by its name** | Only that one, signed in or not. Type it, `web` or `CORP\kim`, and press **Add** |
| **Any account, with its password** | Those they [know the password of](#with-its-password), on a domain too |
| **Any account** | Every person's account on that machine, without its password |
| **System** | SYSTEM on Windows, root on Linux, where the [config file](/docs/machine-config#shell) allows it. Not for files |

![Ticks for each account: Terminal and Get files as web, and nothing as the signed-in user, any account, any with its password, or System](images/sharing-accounts.png)

- **A password is asked for only where it says so.** Give somebody an account by its name,
  and they have all that account can reach.
- **For a server**, name an account: nobody is signed in there.
- **For one job only**, make an account on the machine that can do just that, and share as
  only that one. Without *Mouse and keyboard*, they reach nobody else's files.
- **System is never reached by a name.** *Any account* doesn't include it either, nor the
  accounts of services.
- **On Linux, an account that has `sudo` without a password is as good as root.** On
  Windows, an administrator's terminal opens without administrator rights.
- **The machine's log says which account** was used, and by whom.

#### With its password

For people with an account of their own on the computer or its domain, such as technicians:
tick **As any account, with its password**. They type its name and password when they open a
terminal, choose whose files or send a script, and can do what that account can.

![The terminal of a server, asking for an account's name and its password](images/account-password.png)

- **The computer checks the password itself**, with its domain if it has one: `CORP\kim` on
  Windows, and the name you'd sign in with on Linux.
- **Only the machine sees it.** It's encrypted all the way there, so the relay can't read it,
  and the machine doesn't keep it. It counts until they leave the machine, and a terminal left
  running can be opened again without it.
- **Not for schedules**, nor for scripts left for a machine that's off: nothing is kept to run
  those with.
- **Wrong passwords are limited** to five for each person and ten for everyone in a quarter of
  an hour. The message is the same whether the name or the password is wrong.
- **SYSTEM, root and the accounts of services** can't be used this way, even with their
  password.
- **Network folders** open as that account on Windows. On Linux, what needs a Kerberos ticket
  doesn't: get one with `kinit`.
- **On Linux it's checked by `su`.** A computer that lets only some people use `su` refuses
  everybody here.

Good to know before you tick:

- **Mouse and keyboard is nearly everything** the signed-in user can do, their
  files and a terminal included, even with those unticked.
- **System can't be fully taken back.** Someone who had a terminal or scripts as
  System (root on Linux) could have left themselves another way in.
- **The machine has the last word.** Files, terminals and the rest also have to be
  allowed by its [config file](/docs/machine-config). What it has turned off stays
  off, whatever is ticked.

The owner of a machine's fleet has everything. Others can share or remove it only with the
ticks for that, and [nobody can give more than they have](/docs/fleets#letting-others-look-after-it).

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
someone watching right now. Some machines
[wait before new access counts](/docs/machine-config#new-access), or have it accepted there. The
Access tab lists that under **Waiting**.

## Checking who you share with

Your machines are in your [**fleet**](/docs/fleets). It has a list of changes: each machine
added, each share and group, and each one taken back. The browser of whoever makes a change
signs it with their identity key. The machines read the list, and check each signature and
that its author was allowed to do that. So the relay alone can't add anyone to your machine.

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
