# Security model

Hawk is built so that the relay you run is a messenger, not a party you
have to trust with your screen.

## What the relay can't do

- **Read your screen, input, clipboard, files or shells.** They're
  encrypted between your browser and the machine with AES-256-GCM, under
  keys only the two of them hold. The keys change when a viewer leaves.
- **Read the scripts you save.** They're encrypted with a key that comes from your
  identity key, so only you can open them. The relay sees how many there are,
  how long they are, and when you saved them. It could hand you an older version
  of one: the date beside it is from inside the encryption.
- **Read how your scripts went.** The machine encrypts the copy it leaves on the
  relay with a key your browser made for that machine and handed to it, encrypted.
  The relay sees which machine it's from, when it came, which copies are of the same
  script, and how much was printed. It could lose one, but not change it or pass it
  off as another's.
- **Read or change a script that waits for a machine that's off.** Your browser
  encrypts it with a key the machine made for this and signed, and signs the result
  with yours: for that machine, once, until a day you chose. The machine checks all
  of it, and that you still may, when it's back. The relay sees that one waits, for
  which machine, from whom, how long it is and until when. It could lose it or hold
  it back until its last day.
- **Learn your password.** Your browser derives what it sends from it.
  The relay stores a hash of that, and your identity key encrypted.
- **Give anyone access to your machine.** The machine reads its fleet's list of
  changes, and checks the signature on each itself, and that whoever signed it was allowed
  to. So a relay that tried to add a viewer would be refused. The changes follow one another: none can be left out,
  altered or put elsewhere without it showing.
- **Hurry a machine that waits.** Where [new access or looser
  settings](/docs/machine-config#new-access) wait, or have to be accepted, the machine keeps count
  itself. The relay tells those who could stop it, so a dishonest one could keep quiet. At
  the machine, `hawk-setup waiting` or `sudo hawk-agent waiting` still says what waits.
- **Pose as your machine.** The machine's key lives in its TPM, where it
  can't be copied off. Your browser checks it when you enroll it and signs it into the
  fleet's list, and viewers check every stream against that.

## What the relay can do

- **See who watches what, and when.** It routes the traffic, so it knows
  who's connected. It keeps that as the activity log: who signed in,
  watched, used a shell or files, from which address, and how many
  encrypted bytes went through, but never what they said.
- **Read who may do what.** A fleet's list isn't encrypted: the relay can read the names of
  your [fleets and groups](/docs/fleets), who is in them and what they may do. So can the
  fleet's machines and the people in the list. None of them can change it unnoticed.
- **Refuse service:** drop connections, or not pass messages on. It can
  hold back the end of a share for as long as it cuts the machine off from newer
  changes, but not past the share's end time.
- **Serve a modified dashboard.** The dashboard you load comes from the
  relay. A compromised relay could send one that leaks your keys. That's
  the main limit of a web app, and why the planned native app and
  separately hosted dashboard matter.

## The agent

- **It runs as SYSTEM** on Windows, so it can capture the lock screen and
  UAC prompts. That's what makes them controllable remotely. On Linux it runs as
  root, and the screen is shown by a helper that runs as the signed-in user and has
  none of the machine's keys.
- **Shells, scripts and files run as one of the computer's accounts**: the signed-in
  user, or another whose name the share has. The machine starts them as that account
  without its password, so whoever is given it has what that account has. Or the share asks
  [for the password](/docs/sharing#with-its-password): it goes to the machine encrypted end to
  end, the computer checks it, and it isn't kept or written to a log. A name never
  reaches SYSTEM, root or a service's account, and an administrator's shell on Windows
  isn't elevated. `shell.system`, off unless it's turned on at the machine, allows shells
  as SYSTEM, or as root on Linux, to the owner and to those they ticked it for. The
  machine checks all of this itself, every time, and writes who opened a shell and as whom
  to its own log. The relay's activity log only says that a shell was used, not as whom.
- **A shell left running belongs to the account that opened it**, by its
  identity key. Nobody else sees or reaches it, the machine's owner
  included, and coming back takes the same fresh second factor as opening
  one. It ends when the share does.
- **A script goes by the same rules as a shell**, with a permission of its own: the
  same fresh second factor, the same encryption, and the machine checks each
  time. The relay sees that a shell was used, not the script, its name or what
  it printed. As SYSTEM only for those who may, where `shell.system` is on. The
  machine keeps a record of each that viewers can't erase, and its owner sees
  them all.
- **A schedule stops when its sender's share does.** The machine keeps it, starts it,
  and checks each time that whoever made it still may. The relay can't read, add or
  start one.
- **Ending a process** (in the list of processes) is a privileged request, like
  power actions: it takes the permission, a fresh second factor
  (the relay won't pass it on without), and the machine checks
  again. It's end-to-end encrypted, so the relay logs that a process was
  ended but not which. *End processes* covers those of the accounts they may use;
  *End any process* those of all accounts, for which the request runs as the
  agent. Either way the machine refuses PID 0 and 4, Windows' own
  processes (`csrss`, `wininit`, `smss`, `lsass`, `services`, `winlogon`,
  `svchost`, `dwm`, `fontdrvhost`, System), anything marked critical or protected, and Hawk itself, and it
  names the process by PID and start time, so a reused PID is never hit. A Linux
  machine refuses PID 1 and Hawk itself.
- **A machine checks its own alerts.** Its numbers are sealed for you, so the
  relay can't hold them against a limit; the machine does, and only its owner
  and those they allowed set the limits. What it then asks the relay to pass on ("CPU over 90%") the
  relay and the service that carries it can read, unless you turn details off
  for that way. The relay only uses ways the owner's own account set up,
  whatever the machine asks for, and keeps their addresses encrypted. It
  doesn't call addresses in its own network unless its admin allows it.
- **A phone that's told of alerts listens with a key of its own**, which opens
  nothing else: no machine, no account. The relay keeps only its hash, and what
  waits for the phone encrypted. Removing the phone in Settings ends it.
- **It connects out only.** Nothing listens on the machine, so there's nothing
  to reach from outside.
- **It pins the relay's key**, so a rogue certificate authority or an
  intercepting proxy can't pose as your relay.
- **It only lets in viewers a signed share or group is for**, and only for
  what that allows. It also enforces its own config file, whatever
  the dashboard shows.
- **Terminals, files and System can't be turned on from afar**, even with the owner's
  password, unless someone at the machine
  [allowed it](/docs/machine-config#letting-people-do-more-from-afar). Turning them off always can.

## Protecting your account

The relay is the one gate in front of your machines. Use a long password,
[turn on two-factor](/docs/accounts#two-factor-authentication) and keep
your recovery codes safe. Check **Settings → Sessions** now and then for
browsers you don't recognize; the dashboard also tells you about
[sign-ins from somewhere new](/docs/accounts#sign-ins-from-somewhere-new).
Only [trust a browser](/docs/accounts#trusting-a-browser) that nobody else
uses: on it, your password is enough to sign in.

Prefer a **passkey** to an authenticator app where you can. A code can be
typed into a look-alike page and passed on within its 30 seconds; a
passkey can't be: the browser binds it to this relay's domain and signs
the page's address into every answer, so a passkey used on a phishing page
gives that page nothing it can use here. The relay keeps only its public
key, so a copy of the database doesn't give it away either. It checks the
key's signature counter too: a counter that goes backwards means a copied
key, and is refused (passkeys synced between devices don't count, and
aren't affected).
