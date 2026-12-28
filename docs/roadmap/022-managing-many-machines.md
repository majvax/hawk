# Managing many machines

*Status: under way. Steps 1 to 4 are built, and scripts that run now or on a schedule.*

Someone who looks after a family's PCs, a school's or a company's needs more
than one good remote session: to see how all of them are doing, to be told
when one isn't well, and to do the same thing on ten of them. Products for
that are called RMM (remote monitoring and management). Hawk already has most
of the pieces, one machine at a time.

| | Now | Missing |
|---|---|---|
| See | Live numbers and history, of one machine or all on one page; hardware and programs of each | Which machines have a program, or an old version of it |
| Be told | Alerts decided on the machine, by email, text message, ntfy, Discord, Slack, a webhook, or in the app on an Android phone, closed or not | Alerts sealed for the phone, so the relay can't read them |
| Reach | Screen, terminal, files, processes, power | Waking a PC that's off (#7) |
| Change | Config per machine, signed updates of Hawk | The same settings for a group; Windows updates; installing software |
| Do | A terminal on one machine; a script on many that are online or on a schedule, with all results on one page | Scripts for machines that are off |
| Organize | Tags of one's own, and a search | Groups that settings and jobs apply to |
| Who may | An owner and shares, signed | [Fleets and groups](024-fleets-and-permissions.md) (#27) |
| Account for | The activity log | Reports: uptime, storage running out, what was done |

## What stays

**The relay still can't read or command anything.** Usual RMM servers hold the
power over every PC, which makes them the best thing to break into. Here:

- Numbers, inventories and script output stay sealed for the people who may
  see them. A machine keeps its own history, and a viewer's app puts the
  machines together.
- A script goes to a machine over its sender's own session, or signed by them
  if it's off. The machine checks who they are and what they're allowed, and
  keeps a record of its own. The relay only ever holds it sealed.
- Who may reach a machine is signed by someone allowed to say so, never by the
  relay ([fleets and groups](024-fleets-and-permissions.md)). Whoever installs one is
  told which fleet it joins.

**What shows on the machine is its owner's choice.** An overlay there can ask
for consent, list who is watching, say who manages the machine and show debug
numbers. It's on by default, and so is each of its parts, but none is
required: someone reaching their own computers can turn off any of them, or
all. The activity log and the machine's own record stay either way.

**Alerts with nobody connected** are decided by the machine, since it has the
numbers and its owner's limits. It asks the relay to pass on what happened, by
ways the owner set up. That much isn't sealed: an email or a webhook couldn't
be. The owner can have any way say only that something's up. The app's own
notifications can do better, and carry a sealed one.

## In order

1. *(built)* **All machines on one page:** state, live numbers and history of every
   machine. Linux machines report theirs too.
2. *(built)* **Tags and search.**
3. *(built)* **Alerts decided on the machine**, that reach a phone or a mailbox.
4. *(built)* **Inventory:** hardware, system, installed programs, of one machine at a
   time. Looking for a program on all of them is still to do.
5. **[Scripts](023-scripts-on-many-machines.md)** on one machine, a group, or a schedule.
   *(built)* now, on machines that are online, and on a schedule.
6. **[Fleets, groups and permissions](024-fleets-and-permissions.md)** (#27).
7. **Settings for a group**, Windows updates, installing software: scripts
   with a page of their own.
8. **Reports.**
