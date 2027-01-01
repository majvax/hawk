# Fleets and groups

To let one person use one machine, [share it](/docs/sharing). For a team, or more than a
few machines, use the **Fleets** page:

- A **fleet** holds machines, and other fleets: `Example Ltd` with `Paris` and `Lyon`
  inside.
- A **group** holds people. It says what they may do, and where.

From a terminal, these are [`hawk fleet`](/docs/hawk#fleets) and [`hawk group`](/docs/hawk#groups).

A fleet's page has its **People**, its **Machines** and its **Settings**.

## Who may do what

**People** shows it at a glance: a row for each person, a column for each machine, those of
the fleets inside too.

![The fleet Example Ltd: five people by four machines, what each may do there, and the group or the end date it comes with](images/people.png)

- **Under what someone may do** is why: the groups it comes from, until when, or *one visit*.
  With nothing there, it was shared with them alone, for good.
- **A plus** means a little more than its name says, such as *Can watch +*. A dash is nothing.
  In italics, it hasn't begun yet.
- **Press a cell to change it.** Choose what this person may do on this machine, and [for how
  long](/docs/sharing#for-how-long), or take it back with **Revoke**. What a group gives stays,
  whatever you choose there: open the group to change that.
- **Press a person** for everything they may do and the group each thing comes from, on the
  whole fleet or on one machine.
- **Share with someone** gives a person the same on as many machines as you tick. Each is a
  [share](/docs/sharing) of its own, to change or take back alone. For machines added later
  too, use a [group](#groups).
- **With many**, it shows the first 50 people and 12 machines: type a name to find the others.

![Kim on Workshop: Full control from the group Paris technicians, and what to choose to give them more](images/people-cell.png)

What a machine doesn't have, or its [config file](/docs/machine-config) turns off, nobody can
do there, whatever is listed.

## Fleets

You have a top fleet of your own, made with your first machine, or with **Start a
fleet**. You're its **owner**: you may do everything in it, and nobody can take that
away. On a relay set up [for a company](/docs/relay#for-a-company), the first administrator
makes the company's instead, with its sites inside.

- **New fleet inside** makes one in the fleet that's open, as deep as you like.
- **Add a machine** puts a new machine straight in the fleet that's open. With **Add
  machine** on the Machines page, it goes in your top fleet. If you own several, the page
  says which.
- **Move to…** moves a machine to another fleet. Who may use it changes at once, also for
  somebody connected: those let in by the old fleet are out, and those let in by the new
  one are in.
- **Remove** is there once a fleet is empty: no machines, and no fleets inside.

## Groups

**New group** asks for three things:

1. **A name**, such as `Paris technicians`.
2. **What it covers:** fleets, single machines, or both. A fleet comes with everything
   inside it, whatever is added later included.
3. **What they may do:** the same choices as for a
   [share](/docs/sharing#what-they-may-do). **Custom** has a few more ticks, for looking after
   the fleet.

![The group Paris technicians: putting someone in it for a week, with what that lets them do in a sentence, and what the group is below](images/group.png)

Then put people in it by the email of their account. They need to have signed in once.
They're in it until you take them out, or [between two dates](/docs/sharing#for-how-long).
**Change** gives somebody other dates.

Before you sign, a sentence says what it comes to: *This lets kim@example.com open a
terminal … on 2 machines.* If you have two-factor on, it can ask for a fresh code.

- **Groups add up.** Somebody in two groups may do what either allows. No group takes
  anything away, so to stop someone, take them out of each group that allows it.
- **A group reaches down, never up.** One that covers `Example Ltd` reaches Paris too, and
  is marked *From Example Ltd* there. One that covers `Paris` doesn't reach Lyon.
- **Changes apply at once**, to everyone in the group. A machine can
  [wait before new access counts](/docs/machine-config#new-access), or have it accepted there;
  the fleet's page then lists it under **Waiting**.

## Own permissions only

Some machines aren't for everyone above: a director's laptop, or an office that looks after
itself. Open the fleet's **People**, or the machine's **Access** tab, and tick **Own permissions only**
under **Permissions from above**. Groups that cover what it's in then don't reach it any
more, nor do groups you make later.

![Paris with only permissions of its own: Night shift is ticked and still reaches it, and National IT won't](images/own-permissions.png)

- **Tick the groups that should still reach it.** Before you save, a sentence says who
  won't any more.
- **What's given there stays:** groups that cover that fleet or machine itself, and shares.
- **The owner of the top fleet always reaches it**, and can always undo it.
- **Its [settings](#settings) still come from above.** Only who may use it changes.
- **A machine that's moved keeps this**, wherever it goes.

It takes **Own permissions only** on the fleet above it. To keep a group out, or let it in
again, you also need everything that group may do, where it comes from. So Paris can keep its own
technicians out of a laptop, and not those of the whole company: their ticks can't be
changed. Whoever is kept out can't change a group that still gets in either, or put
themselves in it.

## Settings

A fleet's **Settings** are for every machine in it, those added later included. Turn
terminals on for a whole office, keep every history for 30 days, or turn files off
everywhere, with one change.

**What they're for** fills several in at once, as for [one machine](/docs/machine-config#what-its-for):
*Personal* for Paris turns terminals and files on for all its machines. Look at what it says,
change what you like, then save. It leaves alone whatever machines would keep for good, except
that *Family PC* makes new access wait a day.

![The settings of the fleet Paris, filled in as Personal: terminals and files on, and what saving would do](images/fleet-settings.png)

- **What the nearest fleet says counts.** Paris can say something else than Example Ltd.
  What no fleet sets is each machine's own, from its [config file](/docs/machine-config).
- **It counts more than the machine's file**, and goes back to that once the fleet no
  longer says anything. The machine's **Settings** mark it with the fleet's name.
- **Before you save, a sentence says what it does**, and to how many machines: *Terminals on,
  for 500 machines.*
- **Machines follow within seconds**, or when they're next online. Nothing restarts.

It takes *Change its config*. Turning on what lets people do more (terminals, scripts,
System, files, every display) also takes **Loosen settings**.

**Each machine decides whether that can be done from afar.** By default it can't: a fleet can
turn terminals off, and only someone at the machine can turn them on. Install a
company's machines with `--loosen-from-afar on` to decide it from here, or with `wait` to
have it count a day later. See
[Letting people do more from afar](/docs/machine-config#letting-people-do-more-from-afar).
Everyone else who has *Loosen settings* there is told.

**Those under *Who decides* only go one way**: new versions of Hawk, letting people do
more, when new access counts, and how long the wait is. A fleet can make them stricter, and
each machine then keeps that for good. Going back takes someone at each of them.

## A second person

Large changes can take two people, so that one stolen account can't open every computer you
have. In your top fleet's **Settings**, under **Large changes**, choose from how many machines:
any, 2, 10, 50, 100 or 500. It's off until you do, and only someone with **Everything** can
change it.

From then on, these take a second person:

- **Settings that let people do more**, on any fleet, and moving a machine to a fleet
  with such settings.
- **Giving access** to that many machines or more: putting someone in a group, sharing, or
  letting a group do more or reach farther, also by ending
  [own permissions only](#own-permissions-only).
- **[Handing the fleet over](#hand-a-fleet-over)**, whatever its size.
- **Giving a say in who has access:** *Share one machine*, *Put people in groups*,
  *Change groups* and *Loosen settings*, on however few machines.
- **Turning this off**, or making it weaker.

Taking anything away never takes two.

![Two large changes under Proposed: terminals on in Paris, and someone put in a group, each with Agree and Turn down](images/proposed.png)

- **You sign as always, and it's only proposed.** The page says so before you save. Nothing
  is different yet, and it's listed under **Proposed**.
- **Whoever could make the change themselves can agree to it**, or turn it down. They're
  told, by the ways their alerts go.
- **The owner can go ahead alone after a wait:** a day, 3 days or a week, as you choose. So a
  fleet never gets stuck when nobody else is there. If a proposal of yours shows up that you
  didn't make, take it back and change your password.
- A proposal is over after 30 days, or once what it's about is changed otherwise.

The machines check all this too, so the relay can't get around it. **Smaller changes still
take one person**, also many of them one after another: with *From 10 machines*, someone can
be let in on nine, one by one. The activity log has each of them.

## Hand a fleet over

Someone else can become the owner: whoever takes over your job, or the company you set
the machines up for. In your top fleet's **Settings**, under **Owner**, press **Hand it over…**
and enter the email of their account. They need to have signed in once.

![Handing Example Ltd over to ana@example.com, staying as an administrator, with what that comes to](images/hand-over.png)

**Nothing changes until they take it.** They're told, and find it on their Fleets page:

![What Ana sees: who offers it, what's in it, Take it over and No thanks](images/fleet-offered.png)

- **Until then you can take it back**, under **Owner**. An offer is over after 30 days.
- **You keep nothing**, neither the machines nor what was shared with you, unless you tick
  **Stay as an administrator**. Then you're in a group of that name, which can do everything
  and which the new owner can change or remove.
- **Everyone else keeps the access they have**, and the settings stay.
- **They see the whole list before they decide**: its machines, its groups and who is in them.
- **Its machines count as theirs** from then on, for the relay's
  [limits](/docs/relay#limits-for-each-account) too. If that's more than they may have, it says
  so, and it stays yours.
- **Codes for new machines made before that stop working.** Make new ones.
- **Machines can wait before they let the new owner in**, as with anybody
  [new](/docs/machine-config#new-access). Until then the new owner has what they had there before.
- What was done before stays in your [activity](/docs/accounts#activity), not theirs.
- If the fleet asks for [a second person](#a-second-person), somebody else has to agree
  before it's offered. Without one, whoever gets into your account could give the fleet
  away. Everyone who can do everything in it is told, and can stop it until it's taken.

Someone can own several top fleets that way. **Update every machine first:** an older one
stops following its fleet's changes once it's offered.

## Letting others look after it

These ticks, under **Custom** and **The fleet**, let people do what only the owner could:

| Tick | What it allows |
|---|---|
| **See who is connected** | Who is on a machine right now |
| **See activity** | What everyone did on the machines, and from which address |
| **See who has access** | The people, the groups, and what they may do |
| **Share one machine** | With one person at a time |
| **Put people in groups** | And take them out |
| **Change groups** | Make them, change what they may do and cover, and remove them |
| **Own permissions only** | Say which groups from above reach a machine or a fleet inside |
| **Add machines** | With a code of their own, or a [setup file for many](/docs/machine#many-machines) |
| **Move machines** | It takes this in both fleets |
| **Remove machines** | |
| **Create fleets inside** | And rename them |
| **Remove fleets** | Once empty |

A fleet's [settings](#settings) take *Change its config* and *Loosen settings*, under **The
machine**.

**Nobody can give more than they have.** Somebody with *Change groups* on Paris can only
make groups for Paris, with what they may do there themselves, and for no longer than they
have it. Machines check that too, so the relay can't get around it.

**Everything** has all of these. The others are ticks under **Custom**.

## Good to know

- **Everyone in a fleet's list can read all of it.** The machines, the people and their
  browsers work out who may do what from one signed list, and the relay passes it on. It
  has the names of all the fleets and groups under one top fleet, and the emails of the
  people in them. The pages only show what someone may see, but whoever is root or an
  administrator on one of the machines can read the rest.
  [It will be split later](https://github.com/majvax/hawk/issues/115).
- **The [activity log](/docs/accounts#activity)** has every change: who made a group, who
  put whom in it, which machine was moved where, what settings were changed, which
  groups from above were kept out, and who handed it over to whom.
