# Managing many machines

*Status: not built as a whole. Most of what it needs is.*

Someone who looks after a family's PCs, a school's or a company's needs more
than one good remote session: to see how all of them are doing, to be told
when one isn't well, and to do the same thing on ten of them. Products for
that are called RMM (remote monitoring and management). Hawk already has most
of the pieces, one machine at a time.

| | Now | Missing |
|---|---|---|
| See | Live numbers and history per machine | All machines on one page; hardware and software lists |
| Be told | Alerts, while a dashboard or the app is open | Alerts with nobody connected |
| Reach | Screen, terminal, files, processes, power | Waking a PC that's off (#7) |
| Change | Config per machine, signed updates of Hawk | The same settings for a group; Windows updates; installing software |
| Do | A terminal on one machine | A script on many, now or on a schedule, with its results kept |
| Organize | A flat list | Groups, tags, search |
| Who may | An owner and shares, signed | An admin for every machine of a managed relay (#27); teams |
| Account for | The activity log | Reports: uptime, storage running out, what was done |

## What stays

**The relay still can't read or command anything.** Usual RMM servers hold the
power over every PC, which makes them the best thing to break into. Here:

- Numbers, inventories and script output stay sealed for the people who may
  see them. A machine keeps its own history, and a viewer's app puts the
  machines together.
- A script is signed by the person who sends it. The machine checks that
  signature and what they're allowed, as it does for a session, and keeps a
  record of its own. The relay only holds the sealed job until the machine
  is back online.
- On a managed relay (#27) the admin's key is one more key the machine accepts
  when it's enrolled, and whoever installs it is told.

**Alerts with nobody connected** are the hard part: something that's awake has
to decide. The machine can, since it has the numbers and the thresholds. It
then sends a sealed alert that waits on the relay, and the relay tells the
person's phone "a machine has something to say", without knowing what.

## In order

1. **All machines on one page:** state, live numbers and history of every
   machine. Linux machines report theirs too.
2. **Groups, tags and search.**
3. **Alerts decided on the machine**, that reach a phone or a mailbox.
4. **Inventory:** hardware, system, installed programs.
5. **Signed jobs:** a script on one machine, a group, or a schedule.
6. **Managed relays** (#27): the admin's key at enrolment, and teams.
7. **Settings for a group**, Windows updates, installing software: signed jobs
   with a page of their own.
8. **Reports.**
