# Fleets, groups and permissions

*Status: started. Fleets inside fleets, groups, settings for a fleet, who decides for a machine, the second person, what setup recommends, the relay's own groups and its settings are built. The rest of step 6, and what follows, is still to come. It replaces the fixed modes first planned in [#27](https://github.com/majvax/hawk/issues/27).*

Today a machine has one owner, and a share has one of three roles. That does for
someone and their friends. It doesn't for a company where three people look after
every machine and each site has a team of its own, nor for one person who wants to
say exactly who may do what.

## In short

- **A fleet** holds machines, and other fleets. Permissions flow down.
- **A group** is a set of permissions and the people who have them, as a role is on
  Discord. It covers any number of fleets and machines, and groups overlap.
- **Running the relay and reaching machines are separate.** Each has permissions
  of its own, and neither gives the other.
- **Private, public, managed and custom are starting points** at install. They fill in the
  settings and are then forgotten: a relay has settings, not a mode.
- **Whoever gives access signs it**, and the machine checks. The relay can't.

## Fleets

```
Company                 National IT: everything
├── Paris               Paris IT, and Paris + Lyon IT
├── Lyon                Lyon IT, and Paris + Lyon IT
└── Lille               Lille IT

My machines             Kim: owner
├── Living room
└── Grandmother's       Kim's sister: sees and controls
```

- A fleet with none above it is a **top fleet**. A relay can have many, and they
  know nothing of each other. Every top fleet has one **owner**.
- A machine is in one fleet, chosen when it's added. It has that fleet's
  permissions from the start, with nothing to set up.
- A fleet is inside one other at most. Teams that cover several don't need more:
  their group covers them.
- Moving a machine within a top fleet takes *Move machines* on both sides. As it
  changes who reaches it, nobody can gain by it what the mover doesn't have there.
  To another top fleet, it's enrolled again.

**Own permissions only.** A fleet or a machine can stop taking permissions from
above: a director's laptop that the site's team shouldn't reach. Whoever sets it has
that permission in the fleet above it, so a site can't shut out those over it. They
choose which groups from above still reach it, and the top fleet's owner can always
undo it.

- **For each group kept out or let in**, they also have all that it gives, in the fleets
  above that it comes from. Letting one in needs that for good, keeping it out only now.
- **Whoever is kept out can't get back in by a group that's still let in.** Changing one,
  its people included, takes having what it gives in every such place, not only in what
  it covers.
- **Only permissions stop.** The fleet's settings still come from above.
- **What's kept goes by the group.** Once it's removed, another by the same id isn't it.
- Closing never takes a second person. Letting groups in does, by what they give and
  how many machines they get to.

## Groups

A group has a name, permissions, people, and what it covers: fleets, single
machines, or both.

- **Permissions add up.** Someone in two groups has both. Nothing takes away, so
  what a person can do is a list to read and not a puzzle.
- **People needn't belong to a fleet.** Anyone with an account on the relay can be
  put in a group.
- **Being in one can end:** for some hours, until a date, or from a date.
- **A share is a group of one**, for one machine. Sharing with a friend stays the
  form it is now, and nobody has to learn about groups for it.
- **The log names the person**, never only the group: who, through which group, and
  which of the computer's accounts they used.

### Who can change what

Giving access is three permissions: *Share one machine*, *Put people in groups* and
*Change groups*. Each also takes, in **everything the group covers**, every permission
the group has, before the change and after it.

So nobody gives what they don't have, **nor for longer than they have it**: a technician
added for a day can't let someone in for good, nor change a group. Paris IT can't change *Paris + Lyon IT* nor
take it out of Paris, and National IT can. There are no ranks to keep in order.

The owner has everything and can't be removed. They can hand the fleet over.
Members of a group with every permission can remove each other.

## Permissions on machines

Many small ones, so that anything can be put together. Nobody has to go through them
all: ready-made sets fill them in, and each part has a tick for all of it. Those
marked \* need something Hawk doesn't have yet.

Being in a group that covers a machine shows its name and whether it's online.

**Screen**

| Permission | What it allows |
|---|---|
| Watch the screen | All displays, or the main one only |
| Sound | Hear it, and choose the output |
| Mouse and keyboard | Control it. *In practice nearly all the signed-in user can do, files and a terminal included* |
| Ctrl+Alt+Del | On Windows |
| Sign-in and lock screen | See and use them, and not only an open session \* |
| Read the clipboard | Text and pictures |
| Paste into it | Text and pictures |
| Connect without being accepted | Where the machine asks whoever is there first ([#94](https://github.com/majvax/hawk/issues/94)) \* |

**Files**

| Permission | What it allows |
|---|---|
| See the drop folder | What's in it |
| Get files | Out of it |
| Send files | Into it |
| Drop files on the screen | Where the pointer is: the desktop, an open folder, a program |
| Delete and rename | In the drop folder \* |

**Terminal and scripts**

| Permission | What it allows |
|---|---|
| Terminal | Open one. *The files of the account it runs as, too* |
| Leave terminals running | And come back to them |
| Run scripts | Any script. *The same as a terminal* |
| Run approved scripts | Only those saved in the fleet by someone who may \* |
| Approve scripts | Save them for the fleet \* |
| Scripts for machines that are off | They wait, and run later |
| Schedules | Have scripts run again and again |
| Others' scripts and schedules | See them and their results, stop and pause them \* |
| Others' terminals | See which are open, and close them \* |

**Health**

| Permission | What it allows |
|---|---|
| Numbers | Processor, memory, disks, network, live |
| History | The same over time |
| Processes | See them |
| End processes | Those of the accounts they may use |
| Hardware | The machine's model, disks, graphics card |
| Installed programs | And the system's updates |
| See alerts | What's set, and what happened |

**Power**

| Permission | What it allows |
|---|---|
| Lock | |
| Sign out | *Closes what's open* |
| Restart | |
| Sleep and hibernate | *It may not come back by itself* |
| Shut down | *The same* |
| Wake up | [#7](https://github.com/majvax/hawk/issues/7) \* |

**The machine**

| Permission | What it allows |
|---|---|
| See its config | |
| Change its config | One for each part: screen, sound, clipboard, files, terminal, analytics, updates |
| Loosen settings | Those that let people do more, such as turning terminals on. As far as the machine [takes it from afar](#who-decides-for-a-machine) |
| Change alerts | What's watched, and who is told |
| Update the agent | |
| Rename | |
| Tags | |
| Install programs and system updates | [#98](https://github.com/majvax/hawk/issues/98) \* |

**The fleet**

| Permission | What it allows |
|---|---|
| Add machines | |
| Move machines | Between fleets, with this on both sides |
| Remove machines | |
| Create fleets inside | And rename them |
| Remove fleets | Once empty |
| See who is connected | Now, and to what |
| See who has access | Groups, people and what they may do |
| See activity | What was done, and by whom |
| Export activity | And reports \* |
| Share one machine | With one person, at most what they have themselves |
| Put people in groups | And take them out, without changing what a group may do |
| Change groups | Make them, their permissions and what they cover |
| Own permissions only | Set it for what's below |

The page says what's in *italics* next to the tick. Someone with *Mouse and keyboard*
and no *Get files* can still mail themselves a file, and the page shouldn't suggest
otherwise. Some need another one: *Mouse and keyboard* ticks *Watch the screen*.

### As whom

**Terminals, scripts and files run as one of the computer's accounts.** The group
says which, any number of these:

| As | Asks for a password | For |
|---|---|---|
| The signed-in user | No | Helping whoever is there |
| Accounts by name | No | A share limited to one account; a server |
| Any account, with its password | Yes | Technicians with an account of their own, on a domain or not |
| Any account | No | Senior technicians |
| System | No | The same, where the machine's `shell.system` allows it |

- With none ticked there's no terminal. The page ticks none by itself.
- *By name* and *Any account* never reach SYSTEM, root or the accounts of services.
  On Windows an administrator's shell isn't elevated.
- On Linux, an account with `sudo` and no password is as good as root. The page
  warns about it.
- Files are never System's: there's no drop folder of its own, and sending one there
  would be running it. *Drop files on the screen* is the signed-in user's.
- A password goes to the machine sealed and isn't kept, so a schedule can't use one.
  Wrong ones are limited. [How it's checked](#an-account-with-its-password).
- **System can't be fully taken back.** Someone who had it could have left
  themselves another way in. The page says so before it's given.

#### An account, with its password

- **Signing in is a message of its own**, on the shells' channel and the files': the
  account's name, and its password. The answer has the name to use from then on, as the
  computer writes it. It counts for that viewer until they leave.
- **The computer checks it.** Windows with `LogonUserExW`, as at its screen or else as over
  the network in clear, so that the account reaches network folders. The agent keeps the
  token it gets, not the password. Linux with `su`, started as `nobody`: the agent is a
  static program, which can't load PAM, and root would be let in to everything. `su` goes
  through the computer's own PAM, so its domain and its rules apply.
- **Guessing.** Five wrong ones for each person and ten for everyone in 15 minutes, as many
  computers lock an account after ten. A refusal comes no sooner than 3 seconds after it was
  asked, 7 on Linux as `su` takes its time to say no, and always says the same. So neither
  tells which accounts there are.
- **A shell left running is its opener's**, so they come back to it without the password.
- **It can't end processes.** *Any account* includes it.

**The machine's settings are the limit.** No group opens a terminal where
`shell.enabled` is off, or System where `shell.system` is. Who may change those, and
from where, is [below](#who-decides-for-a-machine). `shell.user` goes: a group names the
account.

Ready-made sets fill the ticks in: *View only*, *Can control*, *Terminal only*,
*Health only*, *Technician*, *Administrators*. A set can be saved under a name of one's
own. A permission added to Hawk later is off in every group, except in those that say
*everything*.

## Who decides for a machine

A company installs 500 machines with terminals off, and needs them a year later.
Nobody should have to visit 500 machines. But on someone's own computer, whoever gets
into their account shouldn't be able to turn terminals on from afar.

So a machine's settings, terminals included, come from its fleet, and each can be
changed there for all of it. Each machine also has the answer to one question: **can
it be changed from afar?** It's given when the machine is added, for three things:

| | From the least strict to the strictest |
|---|---|
| **New access:** groups, people, permissions | **Automatic** · **After a wait** · **Accepted on the machine** |
| **Looser settings:** terminals, System, files, whatever lets people do more | **Automatic** · **After a wait** · **Only on the machine** |
| **New versions** of Hawk | **Automatic** · **When asked**, from the dashboard · **Never** |

*After a wait* is a day unless set otherwise, and those who could stop it are told.
*Accepted* and *only on the machine* take an administrator of that computer.

The machine does the waiting, by its own clock: it keeps what its fleet was before each change
that gives more, and goes by both until then. So what's taken away counts at once, and the
relay can't shorten it. It tells the relay what waits, which tells the people.

**On a managed relay all three are automatic.** Turning terminals on for the company is
one change, and the 500 machines have it within seconds, or when they're next online.

- **From yes to no is done from anywhere. From no to yes, only at the machine**, by its
  administrator, with `hawk-setup` or in the config file. Otherwise a thief with the
  owner's account would first turn it to yes, and no would protect nothing.
- So the 500 machines, added with yes, have terminals turned on and off as often as
  needed. A computer at home, added with no, refuses it, whoever signed it.
- That answer is the only thing that goes one way. All other settings go back and forth.
- **Taking away never waits**: access, or a setting made stricter.
- It's set for a fleet too, and what's in it starts with that. A fleet or a machine
  inside can be stricter than the one above, never less.
- **Whoever installs isn't asked**, unless the fleet lets them choose something
  stricter. Setup says which fleet the machine joins and what it may change by itself.
- A single setting can still be kept at the machine, in its `[[locked]]`.
- Before making many machines stricter, the page says that going back means a visit to
  each, and how many that is.
- A new version is only ever one signed with Hawk's release key, automatic or not.

### What automatic costs, and what makes up for it

An account that can loosen settings for 500 machines is worth stealing. So:

- *Loosen settings* is a permission apart from the others that change the config, and
  asks for a fresh code.
- Before signing, the page says what it does: *Terminals on, for 500 machines.*
- Everyone else who has that permission is told, by the ways their alerts go.
- **A second person**, if the fleet asks for it: a change that loosens settings or gives
  access to many machines waits until another person with that permission agrees.

How a second person works:

- One rule for a whole top fleet says from how many machines giving access is large, and
  how long the owner waits. It takes `*` to change.
- Always large, on however few machines: loosening settings, or giving *Share one
  machine*, *Put people in groups*, *Change groups*, *Loosen settings* or `*`. Weakening the
  rule is too. Otherwise a thief would first let in a second account of their own.
- Whoever could make the change can agree to it or drop it. Both people have to be allowed
  it when it's agreed to, not only when it was proposed.
- **The owner can go ahead alone after the wait**, from 1 hour to a week. Without that, a
  fleet with nobody else would be stuck. It holds when others are there as well: the owner
  could take them out first anyway. Everyone who could stop it is told when the wait starts.
- **Small changes one after another aren't added up.** Nine machines and nine more is two
  small changes. Adding them up would need a time to do it over, and a rule that nobody could
  work out from the page. Each is in the activity.

Whoever has administrator rights on a computer can always change this there, or
remove Hawk. That can't be prevented, only made visible: the machine's activity says
when it was loosened.

## Safe choices when installing

On a private or public relay, whoever installs Hawk on their computer may not know what
a setting opens. So setup recommends:

- **Recommended** is one button, and the first one: terminals, files and System off,
  nothing loosened from afar, and new versions when asked. *Choose myself* is beside it.
- **Each looser choice says what it lets someone do**, in plain words, when it's ticked:
  *Anyone who gets into your Hawk account can read your files and run programs here.*
- The last page lists what's looser than recommended, before anything is installed.
- **A relay can recommend too**, in its settings, for the people on it: no terminals at
  all, for example. Setup shows what comes from the relay and what from Hawk.
- **A relay can only recommend something stricter** than Hawk does. Otherwise a dishonest
  one would talk people into opening their computers. Setup ignores the rest.
- It stays a recommendation: it's their computer. Later, the machine's page shows what's
  looser than recommended, with a way to tighten it. What its fleet decides isn't
  listed: that was agreed to there, and warning of it on 500 machines would say nothing.

On a managed relay it's the fleet that decides, signed by its people, and setup only
says what it is.

## Adding many machines

A code adds one machine and lasts an hour. For 500, a fleet can have **an enrolment
key**: a setup file for as many machines as said, until a date, into that fleet alone.
It goes out with whatever installs programs in the company, and setup asks nothing.

Someone with *Add machines* signs it into the fleet's list, and each machine adds
itself with it. Whoever finds the file can add a machine of theirs, though not reach
any: so it's counted, ends, and can be stopped at any time.

How it's built:

- **The key** is an ECDSA P-256 pair made on the maker's device. `add-key` puts its public
  half in the list, with a name, a fleet, how many and until when. The private half is only
  in the file, as `hawk-key-1.<fleet>.<hash of the fleet's first change>.<key>`, with the
  relay's address and pin, and `remote.loosen` for the new machine's config.
- **The machine signs its own `add-machine`** with that key, after it has checked that the
  list starts with the change the file names. The rule in the three languages takes it only
  while the key counts and whoever made it still has *Add machines* there. So the relay can't
  add one by itself, nor send a machine to another fleet.
- **One at a time for each fleet:** each change names the hash of the one before, so the
  relay gives out turns, and a machine is told the newest change when it's its turn.
- **Running it again** asks the relay whether the machine is in that fleet, so an answer
  that got lost doesn't use the key twice.
- What the machine allows is said **once, when the file is made**, with nothing chosen
  beforehand: with *Never*, turning on terminals for 500 takes going to each.
- A computer that had Hawk before **keeps what it allows**: the file's settings are only for
  a new config.

What it costs: whoever finds the file can add a machine of theirs, which then reads the
list, names included ([#115](https://github.com/majvax/hawk/issues/115)), and could be sent
scripts meant for the whole fleet. The dashboard and the app say so where it's made.

## Permissions on the relay

Running the relay has groups too, apart from those of machines:

| Part | Permissions |
|---|---|
| **Accounts** | See them · Invite people · Approve those who ask · Disable and enable · Remove · Reset two-factor · Sign out their sessions · Limit the addresses they connect from · Change their limits |
| **Activity** | See sign-ins and the relay's own events · See what's done on machines, as far as the settings show it · See names of machines and which are online, likewise · Export it |
| **Settings** | See them · Change them, one for each part: joining, fleets, security, what operators see, limits, keeping, alerts |
| **Fleets** | Create top fleets, if not everyone may · Remove an abandoned one |
| **Upkeep** | See its state and numbers · Make a backup · Download a backup · Update the relay · Renew the certificate |
| **Relay groups** | See them · Put people in them · Change them, only with what they have themselves |

*Download a backup* comes with a warning: it holds every account.

Built so far: the permissions for what an operator can already do, listed in
`relay/src/relay_groups.rs`. The others come with what they're for.

- None of them opens a machine, or shows more of one than the settings allow.
- Whoever has root on the server has them all: it's their relay.
- The same person can run the relay and be in a fleet's groups, given each
  separately. On a friend's relay, the friend is in none of yours.

## The relay's settings

Every setting can be changed at any time, whatever the relay started as. The first
value is what the starting point fills in.

Built so far (`client/src/relay_settings.rs`, with what each start fills in, and
`relay/src/settings.rs`): who can join, confirmed emails, two-factor, addresses that may
connect, what's recommended to whoever installs, what operators see, limits, alerts to private
addresses, and keeping. They're one table on the relay, which the dashboard, the app and the terminal
draw, so each of the others is a line in it once what it decides is built. One
account can be given limits of its own (`relay/src/limits.rs`). A setting nobody
changed is what the relay's environment says, or else Hawk's own.

| Setting | Private | Public | Managed |
|---|---|---|---|
| **Joining** | | | |
| Who can join: invited, anyone once approved, or anyone | Invited | Anyone, once approved | Invited |
| Who can invite | Operators | Operators | Operators |
| Confirmed email needed | If email is set up | Yes | If email is set up |
| **Fleets** | | | |
| Who can create a top fleet | Everyone | Everyone | Operators |
| Where new machines go | Their owner's fleet | Their owner's fleet | The company's |
| New access on new machines | Automatic | Automatic | Automatic |
| Looser settings on new machines | Only on the machine | Only on the machine | Automatic |
| Terminals on new machines | Off | Off | Off |
| Recommended to whoever installs | As Hawk does | As Hawk does | The fleet decides |
| Whoever installs can choose stricter | Yes | Yes | No |
| A second person for large changes | No | No | No |
| New versions on new machines | When asked | When asked | Automatic |
| Machines for each account | No limit | 10 | No limit |
| **Security** | | | |
| Two-factor | Optional | Required | Required |
| Addresses that may connect | All | All | All |
| **What operators see** | | | |
| Names of machines, and which are online | No | No | Yes |
| What's done on machines | No | No | Yes |
| **Limits** | | | |
| Machines open at once, by each account | No limit | 3 | No limit |
| Bandwidth for each account | No limit | 50 Mbit/s | No limit |
| Room for results | 64 MB | 16 MB | 256 MB |
| Alerts to private addresses | No | No | Yes |
| **Keeping** | | | |
| Activity | 90 days | 90 days | 365 days |
| Backups | Daily, 7 kept | Daily, 7 kept | Daily, 30 kept |

**Custom** is a fourth way to start, where nothing is filled in: each question has to be
answered, with what the other three would say shown next to it. Installed by a script,
it stops and lists the options that are missing.

Someone who wants a managed relay and their own machines beside the company's starts
from *Managed* and lets everyone create a top fleet.

What the relay needs to start stays on the server: address, port, certificate,
proxies, folders and the mail server. Setup asks for them and `hawk-setup` changes
them, not an account.

**What operators don't see is a courtesy.** Whoever hosts a relay can find out who
connects to what and when. The settings page says so. Root's commands follow these two
settings as well, so they mean one thing, and turning one on is in the log. Whoever makes an
account or adds a machine is told what operators see, and that it's a courtesy.

### Four things no setting changes

- Changing the relay's settings never moves a machine that's there, or gives anyone
  access to it.
- The relay never gives access. A person does, and the machine checks.
- A machine never takes changes more easily than was chosen on it.
- The machine's settings are the limit to what any group allows.

## Where each thing is done

| | `hawk-setup` | `hawk-relay manage`, on the server | Dashboard, app and [`hawk`](https://github.com/majvax/hawk/issues/113) |
|---|---|---|---|
| Starting point | Yes | | |
| The relay's settings | Yes | Yes | Yes |
| Relay groups, accounts, invites | The first account | Yes | Yes |
| Fleets, machine groups, shares | The first fleet's name | Shows them | Yes |

**The server can't change who reaches a machine**, since that takes a person's key.
If it could, whoever broke into it could open them all.

### Setting up a relay

1. *What's it for?* Private, public, managed or custom, and what each fills in.
2. Every setting, a page at a time, filled in. Enter keeps it. *Keep the rest* skips
   to the end. With custom nothing is filled in, and none can be skipped.
3. Managed and custom: the company's name, its sites, and the first administrator's
   email. Each can be left for later.
4. A page with everything chosen, then the install.
5. An invite link for the first person, by email too if there's a mail server. When they
   sign in and say so, their device creates and signs the fleet and its sites.

Every answer is also an option of `hawk-setup install relay`, for scripts.

Built (`setup/src/wizard.rs`), and for Docker `HAWK_START`, `HAWK_SETTINGS`,
`HAWK_COMPANY`, `HAWK_SITES` and `HAWK_FIRST_ADMIN`. The answers are written as what each
setting starts as, so *Undo* goes back to them, and nothing says which start it was.

The company goes with the first account's invite (`relay/src/company.rs`), and stays with
that account until its fleet is made or refused. Only that account is told. With an email
address the invite works for no other, so a forwarded link or one read in the log is no use
to anyone else. Not built: who can create a top fleet, and where new machines go.

### Changing access

- **Fleets** is a page with the tree. Each one shows its machines, its people and
  its groups, with those that come from above marked.
- **A group** is a page of ticks, people and what it covers.
- **What can Ana do here?** lists it for one person and one machine, each with the
  group it comes from.
- Before signing, it's said in full: *This lets Ana open a terminal as any account
  on 14 machines.* It takes a fresh code, as sharing does now.

## How it's signed

Now, an owner signs one grant for each person and machine. With ten technicians and
500 machines that's 5,000, signed again at each change, and nothing says whether
someone who isn't the owner was allowed to sign.

Instead, each top fleet has **a list of changes**, each signed by who made it:

```
hawk-fleet-v1
fleet=<id of the top fleet>
number=42
previous=<SHA-256 of change 41>
by=<their public key>
time=<unix seconds>
change=group
id=paris-it
name=Paris IT
permissions=screen.watch,files.get@user,terminal.open@user
covers=fleet:paris
```

- What a change needs are lines like the others, and not JSON: programs in three
  languages have to read it, and JSON readers differ on repeated names, numbers and
  odd text. Where two of them differ, someone has access on one machine and not on
  the next.
- **The account is part of the permission.** Otherwise whoever is in a group with
  *Terminal* as the signed-in user, and in another with *Run scripts* as System, would
  have a terminal as System.
- **A permission that a machine doesn't know is kept**, so one with an older Hawk still
  reads its fleet's list. A *kind of change* it doesn't know ends the list there, since
  nothing after it can be relied on.
- `time` never goes back from one change to the next. The relay refuses one that's
  ahead of its clock.

- **Own permissions only** is `change=own`, with the `place`, whether it's `on`, and the
  groups `kept`.
- **Handing a fleet over** takes two people: `change=offer` by the owner, with the `person`,
  their `address`, and in `stays` the group that's made for the owner then, or nothing;
  and `change=take-over` by that person, within 30 days. `change=end-offer` is for either
  of them, or anyone with every permission on the top fleet. Both leave every group they
  were in, and what the one before proposed is dropped. It keeps its id and its first change,
  which is what machines pin. To a machine that waits with what's new, the new owner is
  somebody new.
- **A second person** is in it as well: `change=second-person` sets the rule,
  `change=propose` holds the change that `what` names with its own lines, and
  `change=agree` and `change=drop` name the proposal by its number. So machines
  refuse a large change by one person whatever the relay says. The wait counts from
  the proposal's `time`; the relay refuses one that's behind its clock too.
- The first one creates the fleet and names its first owner's key.
- Whoever reads the list goes through it from the start, and ignores it from the
  first change its author wasn't allowed to make at that point. So a change made by
  an administrator who left since is still good, and a new one from them isn't.
- Names of fleets, groups and people's addresses are in it. Otherwise a relay could
  swap *Paris* and *Lyon* on the page, and have someone sign the wrong thing.
- A fleet's settings are in it as well, so the relay can read those, though not change
  them. Those of a single machine stay sealed, as now.
- The relay keeps the list and refuses a change that doesn't follow the newest. Two
  people at once: the second is shown the first's change and tries again.

**A machine** pins the top fleet when it's enrolled: its first change, bound to the
one-time code as the owner's key is now. It remembers the newest change it saw and
never goes back. When someone connects, it works out what they may do from the list
and its settings. Being online isn't needed for a change: it catches up when it
returns, before it lets anyone in.

**What a dishonest relay can still do** is hold a change back, so that a machine goes
on accepting someone who was removed. It can now too. Two things make it harder:
everyone who connects brings the newest change they know, signed, and the machine
then lets nobody in until it has those before it too; and access with an end date
ends by itself.

**Scripts that wait and schedules** are checked again when they run. One stops when
its author may no longer run it, so schedules needn't be the owner's alone.

## What happens to what's there

Nothing is moved over. Machines are enrolled again and shares made again. That's
acceptable until there's a stable channel, which is why this comes before it.

## In order

Each one is a pull request that works by itself.

1. **The list of changes**, and working out permissions from it: in `client/` for
   the relay, the Linux agent, the app and `hawk`; in C++ for the Windows agent and
   in TypeScript for the dashboard. One file of examples tests all three.
2. **Everyone has a top fleet**, and shares go through it with the permissions
   above. Pages change little: a share has ticks instead of three roles.
3. **As whom** a terminal runs, on Windows and Linux, and `shell.user` goes.
4. **Groups and fleets inside fleets**, with their pages.
5. **Settings for a fleet**, who decides for a machine, and what setup recommends. In
   four parts: the settings, with looser ones automatic or only on the machine; then
   waiting and accepting; then the second person; then setup.
6. **The relay's settings and its groups**, in the dashboard and the relay's TUI,
   and the starting points in setup.
7. **Own permissions only**, then handing a fleet over.
8. **Enrolment keys**, for many machines.
9. **Any account, with its password**, on a domain too.

## Decided

1. **A machine gets the whole list at first**, names of other sites included. Giving
   each its own part is [#115](https://github.com/majvax/hawk/issues/115), for later.
2. **An owner can name a successor**, who can take the fleet over after a wait during
   which everyone with every permission is told. Built with
   [#99](https://github.com/majvax/hawk/issues/99).
3. **A public relay starts with joining once approved.** Anyone at once is a choice.
4. **Who has access to a machine is shown** to those with *See who has access*.
5. **The dashboard gets the pages first.** [`hawk`](https://github.com/majvax/hawk/issues/113)
   comes soon after.
