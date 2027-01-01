# Accounts and sign-in

Accounts are by invitation only, unless whoever runs the relay
[lets people join](#letting-people-join).

## The first account

On its first start, with no accounts yet, the relay logs a one-time link:

```
no accounts yet. Create the admin account at: https://relay.example.com/invite/...
```

Open it to create the first account, an **administrator**: it may do everything on the
relay. Only someone who can read the
relay's output can do this. Restarting the relay before the link is used
replaces it with a new one.

## Inviting people

An administrator, or someone who [may invite people](#who-runs-the-relay), makes invite
links in the **Admin** tab. Each works once and
expires after 7 days, and unused ones can be revoked. Send the link to the
person; they choose their own email and password.

## Letting people join

Under **Admin → Joining**, someone who may change it chooses who can have an account without
an invite. Invite links keep working whatever it says.

| Who can join | What happens |
|---|---|
| **Only who's invited** | There's no way to ask. How every relay starts. |
| **Anyone, once approved** | The sign-in page has **Ask for an account**. They choose an email and a password, and can say who they are. Nothing works until someone approves them. |
| **Anyone** | The sign-in page has **Create an account**, and they're in. Think twice on a relay anyone can reach. |

![Joining set to anyone once approved, and two people who ask to join](images/asking-to-join.png)

Those who asked are listed first in the **Admin** tab, for whoever may
[approve them](#who-runs-the-relay).

- **Approve** lets them in. **Refuse** deletes what they entered; they can ask again.
- **What they say about themselves isn't checked.** *Not confirmed* means that not even the
  address is known to be theirs.
- With a [mail server](/docs/relay#email), those who may approve are told that someone waits, at
  most once an hour, and people are told the answer.
- Someone who gives an address that already has an account gets the same answer as anyone, and
  the address's owner is told by email. Without a mail server or approval that can't be hidden.
- One address can ask for 5 accounts an hour, and at most 200 people can wait at once.

## Who runs the relay

Under **Admin → Groups**, share out the work of running the relay. Give a group a name,
tick what it may do, and put people in it by email. They need an account first. Someone in
several groups may do what any of them allows.

![The Admin tab's Groups section: Administrators, who may do everything, and a Help desk group](images/relay-groups.png)

| Part | What you can tick |
|---|---|
| **Accounts** | See them, invite people, approve or refuse [those who ask](#letting-people-join), disable and enable them, reset their two-factor, lift their [limits on addresses](#limit-where-your-account-works), give one [limits of its own](/docs/relay#limits-for-each-account) |
| **Activity** | See sign-ins and what's done on the relay itself, see what's done on machines, see names of machines and which are online. The last two only as far as the relay's settings [show them](/docs/relay#what-operators-see) |
| **Settings** | See them, change each part of them: who can join, security, what new machines are recommended, what operators see, limits, alerts, how long things are kept |
| **The relay itself** | See its version, address, certificate and backups, and how much it does; back it up now. For [`hawk relay`](/docs/hawk#the-relay) |
| **Groups** | See them and who is in them, put people in them and take them out, make, change and remove them |

*Everything* also covers whatever a later Hawk adds. **Administrators** has it, and is there
from the start with the first account in it. It's a group like any other: rename it, or add
people to it.

- **Nobody gives more than they have.** Someone who only looks after accounts can't make a
  group that changes the settings, or join one.
- **Nobody acts on an account that may do more** than theirs. A help desk can't reset an
  administrator's two-factor.
- **Somebody can always do everything.** The last account that can isn't disabled or taken out.
- The Admin tab shows people only the parts they may see. A change takes effect at once.

**No group here opens a machine**, or shows what's on one. That's up to the machine's owner
and its [fleet](/docs/fleets), whose groups are separate.

## Passwords

At least 10 characters. **Your password never leaves your browser.** The
browser derives two keys from it: one that signs you in, and one that
unlocks your **identity key**, which your screen sessions are encrypted
with. The relay stores your identity key only in encrypted form.

That means the admin can't reset your password for you. Change it in
**Settings** while you still know it; that also signs out your other
sessions.

## Two-factor authentication

Strongly recommended. With it, a stolen password isn't enough to reach
your machines. Two kinds of second factor work, and you can have both:

- **A passkey**: a security key (YubiKey, Titan), Windows Hello, Touch ID,
  or your phone. Nothing to type, and it can't be phished: it only answers
  this relay's own pages.
- **An authenticator app**: a 6-digit code from Google Authenticator,
  Aegis, 1Password, ...

### Turning it on

1. **Settings → Two-factor authentication → Add a passkey** (or **Set up
   an authenticator app**).
2. For a passkey: name it, enter your password, and follow your browser's
   prompt: it asks where to keep it. For an app: scan the QR code (or type
   the key in) and enter the 6-digit code it shows, and your password.
3. **Save the 10 recovery codes** it gives you (*Copy* or *Download*).
   They're shown only once. Each signs you in once if you lose your
   passkey or your phone.

You can have up to 8 second factors, passkeys and apps together, and any
of them works. Adding or removing one signs out your other sessions, and
needs your password (the first) or a fresh second factor (later ones).

**Passkeys don't work in Hawk's app**, nor on a dashboard hosted
away from the relay's domain (see
[Running the relay](/docs/relay#passkeys)): there, sign in with a code. If
you use the app, keep an authenticator app as well, or your recovery
codes at hand. Passkeys are also tied to the relay's domain: if the
admin changes it (or turns passkeys off), yours stop working, and an
account with only passkeys signs in with a recovery code.

### Signing in

After your password, use your passkey (offered first when you have one),
or enter the current code from your app, or one of your recovery codes in
the same box. Each recovery code works once; make a new set in Settings
(**New recovery codes**) when you run low. A passkey is a second factor
here, not a replacement for the password.

### Trusting a browser

Tick **Trust this browser** when it asks for your second factor, and signing
in there takes only your password for the next 30 days (less if the admin
says so). Only do it on a browser that's yours.

- It only makes signing in easier. The
  [sensitive actions](#confirming-sensitive-actions) below still ask.
- The 30 days count from when you ticked it, however often you sign in.
- **Settings → Sessions** lists your trusted browsers, up to 10. **Forget**
  one, or all of them. Revoking a session forgets its browser too.
- Changing your password, or adding or removing a second factor, forgets
  them all.

It isn't offered in Hawk's app, or on a dashboard hosted away from the
relay: the browser can't keep it safe from other scripts there.

### Confirming sensitive actions

Some actions ask for your passkey or a fresh code if you haven't used one
in the last 5 minutes:

- adding, renaming, verifying or removing a machine
- sharing a machine, or changing or ending a share
- changing your password, adding or removing a passkey or an
  authenticator, new recovery codes
- any change in the Admin tab
- **taking control** of a machine, **transferring files**, and **opening a
  shell**: the screen shows **Take control** (or **Confirm**) until
  you do

Watching a screen and reading its clipboard don't ask.

### Lost your phone (or passkey) and your recovery codes?

An administrator can **Reset two-factor** for your account in the Admin tab. It
removes every passkey, authenticator and recovery code, and signs you
out. Then sign in with your password and set it up again.

Nobody can reset their own there, only with
`hawk-relay reset-two-factor <email>` [on the relay's computer](/docs/relay#manage-it-from-the-terminal).
Keep your recovery codes somewhere safe.

### Requiring it for everyone

Under **Admin → Security**, **Two-factor for every account** sends everyone who doesn't have it
to set it up (a passkey or an authenticator app) as soon as they sign in.
They can't do anything else until they have. Whoever turns this on needs
it first.

**Trust a browser for**, below it, sets how long
[a trusted browser](#trusting-a-browser) goes without being asked, or
**Never**. Shortening it applies to browsers already trusted.

## Email confirmation

If the relay has a mail server (see
[Running the relay](/docs/relay#email)), new accounts get a link to
confirm their address. It works for 24 hours, in any browser.

![The email with the link: Confirm your email address, with a button](images/confirm-mail.png)

**The account can't sign in until its address is confirmed.** Signing in with
the right password sends the link again, at most once a minute. Accounts nobody
invited are deleted if the link isn't opened in time.

Those who [run the relay](#who-runs-the-relay) can sign in without, so they can
mend a mail server that doesn't work, or turn off **Confirmed email needed** under
**Admin → Joining**. Then everyone can sign in without, but until the address is
confirmed the account **can't add machines, and no one can share a machine with
it**. The dashboard shows a banner with **Send the link again**.

The relay also emails you when your sign-in settings change: a passkey or
an authenticator added or removed, new recovery codes, a sign-in with a
recovery code, a password change, or a reset by the admin; and when
someone signs in [from somewhere new](#sign-ins-from-somewhere-new). If you didn't
make the change, change your password and check your sessions. A security notice never has a
link in it: open the dashboard yourself.

## Sessions

A sign-in lasts 30 days in that browser. **Settings → Sessions** lists
every browser you're signed into, with the IP address each signed in from.
You can end any one, or all but this one.

### Sign-ins from somewhere new

When someone signs in to your account from an address or a browser it
hasn't been used with, every other dashboard you have open says so at the
top, and the relay emails you if it has a mail server. Answer it:

- **It was me**: that place is known from now on.
- **Not me: sign out everywhere else**: ends every session but the one
  you're in, and forgets every other trusted browser. Whoever it was has your password, so change it right away.

Your first sign-in is only remembered. "New" is judged loosely, to keep
this quiet: an address close to one you've used, or an update of the same
browser, isn't new. A phone on mobile data can still set it off now and
then.

An alert stays for 30 days if nobody answers it, and the sign-in itself is
marked in your activity. The new session never sees the alert about
itself. To stop them, untick **Tell me about sign-ins from a new address or
browser** under **Settings → Sessions**; with two-factor on, that asks for
your passkey or a code.

Behind a reverse proxy the relay has to be told which proxy to trust, or
every sign-in looks like it comes from the same address: see
[Running the relay](/docs/relay#behind-a-reverse-proxy).

Signing in on a new browser asks for your password again. That's what
unlocks your identity key in that browser.

## Limit where your account works

**Settings → Allowed networks** limits your account to the addresses you
name, such as home and the office. From anywhere else, signing in is refused
even with the right password, and a session that's already open stops working
until you're back. Your machines aren't affected.

- **Only allow**: addresses or networks, one per line. Empty means anywhere.
- **Never allow**: these are refused even if the first list has them.

The page shows your address now, and won't save lists that would lock you
out. Home connections often change address, though: if yours does and you
can't get in, ask the admin to use **Clear networks** in the Admin tab. If
you are the admin, run this on the relay's computer ([more
commands](/docs/relay#manage-it-from-the-terminal)):

```sh
sudo /opt/hawk/hawk-relay clear-networks you@example.com
```

Refused attempts are in your activity as "Address refused" or "Sign-in failed".

## Activity

The relay keeps a log of who did what, and from which address:

- **Settings → Activity**: your sign-ins (and failed ones, with the
  address they came from), changes to your password and second factors,
  what you did on any machine, and everything anyone did on the machines
  you own or may see the activity of.
- **A machine's Activity tab**: for its owner and those with *See activity*, every view of
  it and what was done in it. Anyone else sees only their own.
- **Admin → Activity**: for those who [may see it](#who-runs-the-relay), every account's
  sign-ins and what's done on the relay itself. That includes failed sign-ins for addresses
  that have no account, and networks the relay's
  [address lists](/docs/relay#limit-who-can-connect) kept out. What's done on machines is
  only there if the relay's settings [show it](/docs/relay#what-operators-see).

What's recorded: sign-ins and failures, wrong second-factor codes and
passkey answers, step-ups (and whether with a passkey, a code or a recovery
code), password and two-factor changes (which kind of factor), browsers trusted and forgotten, invites, accounts disabled,
machines enrolled, renamed, moved and removed, shares granted and revoked, fleets and
groups made, changed and removed, people put in groups and taken out, the relay's own groups
included; each
view's start, end and length, when it took control, and the first time it
used a shell, files or pasted a picture, with how much shell and file
traffic went each way; power actions, Ctrl+Alt+Del, processes ended
(not which: that's encrypted), config changes and update installs. Not what any of it carried: the relay can't read it.
Never a password, a code or a key.

Events are kept 90 days unless the relay's operator sets otherwise. The
address is the one the relay sees: behind a reverse proxy, the proxy's,
unless the operator [named it as trusted](/docs/relay#behind-a-reverse-proxy).
It's shown to whoever it was, the owner of the machine it was on, those with *See
activity* there, and those who may see everyone's, as above; not to the account something was done to (a shared user doesn't see
the owner's address on the share).

## Disabling an account

An administrator can disable an account in the Admin tab. It's signed out at
once, and the machines it owns are disconnected until it's enabled again.

Failed sign-ins are limited to 10 per 15 minutes from one address.
