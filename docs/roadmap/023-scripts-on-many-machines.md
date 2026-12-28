# Scripts on many machines

*Status: built. Step 5 of [managing many machines](022-managing-many-machines.md).*

Run a script on one machine, on all with a tag, or every night, and see how it
went on each. It's the most useful part of looking after many computers and
the most dangerous: whoever can send one runs anything everywhere. So it adds
no new way in. A script goes where a shell already may, by the same rules.

## How it works

1. You write a script or pick a saved one, choose the machines, and send it.
2. Your browser or app opens a session with each machine, as **Overview** does
   for its numbers, and sends the script over it, sealed.
3. The machine checks who you are, runs it, and sends the output back over the
   same session as it comes. Your browser or app opens it: all machines on one
   page.
4. The machine keeps the output too, for when you come back later.

A schedule is kept and run by the machine itself, so it goes on with the relay
down. The results stay there too.

| Who | Sees |
|---|---|
| The relay | That an account sent a machine a script, when, and how much it printed; of one that waits, how long it is and until when. Not its name, text or output |
| The machine | All of it, in a record of its own that a viewer can't erase |
| Others with a share | Nothing, unless theirs allows a shell |

## Reading the results

Ten machines can fail in ten ways, so one page has them all, opened and
readable, with no machine to visit:

- **Failed first**, then still running, then done, with a count of each.
- **The same output is one entry:** *7 machines: done*, *2 machines: "no space
  left on device"*, *1 machine: "permission denied"*. Names, times and numbers
  that differ don't split a group.
- Each entry shows its last lines, where the error usually is, and opens to
  the whole output of each machine.
- **Search** through all of it, **send again to those that failed**, and save it
  all as one file.

A machine that has gone off since can't be asked for its output. So the relay
also keeps a copy sealed for your account, which only your browser and app can
open.

## Who may

- **The owner**, and a share that includes a shell, for as long as it lasts. A
  schedule is the owner's only: it would outlive the share.
- **A fresh code**, for accounts with a second factor, as for a shell.
- **As whom:** the user the agent runs as on Linux, and whoever is signed in on
  Windows. As SYSTEM only when the owner asks for it, where the machine's config
  already allows such shells (`shell.system`).
- **Off** with `scripts.enabled = false` in the machine's config, and wherever
  `shell.enabled` is false. Both are for the machine to lock, as now.

## Against mistakes

Most harm will come from an honest script sent to the wrong machines.

- The machines are listed by name before it's sent, never only a tag or a
  count. More than one asks again.
- *Try on one first* sends it to one machine, and to the rest when you've seen
  how it went.
- A time limit, ten minutes unless you say otherwise. Then it's stopped with
  everything it started. **Stop** does the same on all of them.
- One at a time on each machine, and five waiting.
- Sent twice by a bad connection, it runs once: each has an id the machine
  remembers.
- The script can be 64 KB, and the last 256 KB of output is kept, for the last
  hundred runs.

## Schedules

- On days of the week, once a month, or every few hours counted from midnight,
  by the machine's own clock. A shorter month uses its last day.
- Kept by each machine, with an id they share. A turn's id is the schedule's
  with the time it was due, so the results of one night are one page, and a
  clock set back doesn't run it twice.
- Missed by more than five minutes, it runs once when the machine is back, or not at
  all if you'd rather. A turn that comes while the last still runs is passed
  over, and so are those while it's paused.
- Whether it still may run is checked at each turn: scripts and shells on,
  `shell.system` for one as SYSTEM, and the same owner.
- At most 20 on a machine, with the last 30 runs of each, within the hundred.
- Not built: telling you when one fails. It would be one more kind of
  [alert](022-managing-many-machines.md), decided on the machine.

## Saved scripts

- Sealed with a key drawn from the account's identity key, which the relay only
  has wrapped. It's the same wherever the account is signed in, and stays when
  the password changes.
- A browser keeps it beside the identity key, where a page can use it but not
  read it out. One that was signed in before there was one asks for the password
  once.
- The seal has the script's id in it, so the relay can't pass one off as
  another. It can hold back a newer version; the date shown comes from the seal.
- Saving says which version it was made from, so two devices don't overwrite each
  other.

## A copy of the results

- The machine sends it as soon as a script ends, so runs nobody watched have one
  too. It's sent until the relay answers that it has it.
- Whoever sends a script or a schedule hands the machine a random key, and the same
  key sealed with their account's. The machine seals with the first and sends the
  second along. So the account needs no key pair of its own, only someone who had
  the key can have made a copy, and a machine can open nothing but its own.
- The key is bound to the machine, and each part to its run, so the relay can't
  pass one off as another.
- The relay takes one only for an account that has access to that machine. A machine
  gets an eighth of an account's room at most, so a shared one can't push out the
  rest.
- Reading one asks for no code: it does nothing on any machine.

## Machines that are off

A session needs the machine to be there. For one that's off, the script waits on
the relay, so it can't be a session's: it's sealed for the machine and signed by
the sender.

- The machine publishes a key for this, signed with its own, and changes it every
  week. The relay can't swap it for one of its own. The machine keeps the old one
  until nothing sealed for it can still run, then forgets it.
- The sender signs the machine's id, the script's hash and id, and a last day
  to run it, a week away at most. The relay can hold it back or drop it, not
  change it, send it elsewhere or run it again: the machine remembers those it
  took for as long as they could come back.
- The machine checks the signature and that the sender still may, when it
  has it and not when it was sent: access taken away meanwhile counts.
- One that can't run, say because PowerShell isn't there, is a run that failed, so
  its sender reads why in the results. Only what says nothing about its sender is
  for the relay to pass on: too late, refused, or sealed for a key that's gone.
- A machine whose clock is behind the sender's holds it until it knows the time.
- Five wait for a machine from each account, and the sender can take one back.
  Leaving one takes a fresh code, as running it does. Reading how it went doesn't.
- On Windows it's held until somebody is signed in to run it as, unless it's for
  SYSTEM.

## In order

1. *(built)* Run now on machines that are online, on Linux and Windows, with all results
   on one page.
2. *(built)* Schedules, kept and run by the machine.
3. *(built)* Saved scripts, sealed with the account's own key.
4. *(built)* A copy of the results on the relay, sealed by the machine.
5. *(built)* Waiting for machines that are off.

Installing programs, Windows updates and settings for a group then build on
it, as scripts of Hawk's own with a page for each.
