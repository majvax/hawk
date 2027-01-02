# Changelog

Each release's section becomes its release notes (see
`.github/workflows/release.yml`). Newest first.

## Unreleased

- **Machines have pages now**, in the dashboard and the app. *Machines* shows them all, as an
  **Overview** with their charts or as a **List** grouped by fleet or tag, and finds those that
  **need attention**. Press one for its own page: its numbers, busiest processes and hardware,
  who may use it, its settings, its activity, and **Power** without connecting first. Looking at
  it isn't watching, and nobody is told you're connected.
- **A terminal without the screen.** **Terminal** and **Files** open those alone: the machine
  captures nothing and sends no picture. Update the relay, the dashboard and the app together.
- **An open machine has the window to itself**, under one thin bar. Turn on its **Terminal**,
  **Files** or **Analytics** beside the screen, in the dashboard and the app, and drag the line
  between them. **Control** takes the mouse and keyboard and gives them back, and what there is
  to say shows over the picture for a moment. On a phone, one part shows at a time, and the
  machine sends no picture behind the others.
- **A machine's settings, in plain words.** The few that matter come first: what it allows, who
  may change that from afar, alerts, updates and its name. Each says when a fleet or someone at
  the machine decides it, and what it opens where it's more than recommended. The rest of its
  config file is under **Advanced**. In the dashboard and the app.
- **Say what a machine is for**, and its settings fill themselves in: *Recommended*, *Personal*,
  *Server* or *Family PC*. Choose it when you add a machine, in `hawk-setup`, with `--profile`,
  on a machine's **Settings**, or on a fleet's for all of its machines at once. Nothing counts
  until you save, and each setting can still be changed.
- **The screen of a Windows PC without a graphics card**, such as a virtual machine or a server:
  it encodes with the processor, at up to 30 frames a second. Before, no picture came at all.
  When none comes from a machine, the dashboard and the app now say so after ten seconds.
  The app on Windows shows machines there too: without a graphics card it only said it couldn't.
- **Fixed:** an alert that waited for the relay could get lost on a slow connection, a file just
  sent wasn't in the dashboard's list until it was opened again, and a terminal as SYSTEM
  wasn't offered while the machine's default shell was chosen.
- **Read at the machine what really applies there**, and which fleet decided it: in `hawk-setup`'s
  window, with `hawk-setup status`, and with the new `sudo hawk-agent status` on Linux. Before,
  `hawk-setup` said terminals were off while the fleet had them on.
- **A machine you can't use any more is said**, where its view or its page was: it was removed, or
  your access ended. Before, the list came back without a word.
- **The sound button says *No sound*** when the machine doesn't send any, rather than *Sound on*.
- **Your machines from a terminal, with `hawk`.** It signs in to your relay from your own Linux
  computer, lists your machines, and opens a terminal on one without a browser or the app. `F12`
  leaves it running there, to go on with later, here or in the dashboard. It isn't in the releases
  yet: see *From a terminal* in the docs to build it.
- **Scripts from a terminal.** `hawk run office clean-up.ps1` runs one on a machine as if it were
  here, with its output and its exit code. On several, by name or with `--tag`, it shows what
  failed first and puts those that said the same together. It runs the ones you saved, too.
- **Earlier scripts from a terminal, and for machines that are off.** `hawk run --wait 1d` leaves a
  script for those until they're back. `hawk runs` lists what you ran and what still waits, shows
  what it printed, stops it or takes it back.
- **Schedules from a terminal.** `hawk schedule new web-1 db backup.sh --every day --at 03:00` has
  machines run a script by themselves. `hawk schedules` lists them, with when each is next and how
  it went last, and `hawk schedule` shows, changes, pauses and removes one. In `hawk`'s full window,
  they're behind `h` and then `s`.
- **Whole fleets from a terminal.** `hawk setup-file new Paris --machines 50 --later a-day-later`
  makes one setup file for many machines, and `hawk setup-files` lists them. `hawk fleet own-only`
  lets only its own groups reach a fleet or a machine, and `hawk fleet hand-over` offers a fleet to
  its next owner, who takes it with `take-over` or turns it down with `decline`. All of it is
  behind `f` in the full window too.
- **`hawk` is in the releases**, for Linux and now Windows: one file each, for x64 and, on Linux,
  ARM. `hawk update` installs the next version after checking its signature and that it runs, and
  the full window says when there is one.
- **Fixed in `hawk`:** a script with Windows' line endings failed on Linux machines, and `F12` didn't leave
  a terminal on a Windows machine from some terminal programs.
- **A machine's page as commands.** `hawk show`, `processes`, `programs`, `activity` and `settings` print
  what the page shows, and `hawk set`, `power`, `end` and `update` change it. Every list of `hawk` now
  takes `--json`: fleets, groups, who has access, proposals and setup files too.
- **Run the relay from your own terminal.** `hawk relay` has the pages of `hawk-relay manage`, and its
  commands, for an account that may: the accounts, invites, those who ask to join, groups, settings
  and what happened. `m` opens them in `hawk`'s full window. Two new permissions go with it: to see
  how the relay itself is doing, and to back it up. `hawk-relay` also lists and revokes invites now,
  with `invites` and `revoke`, and its screen lifts an account's limits on networks.
- **Files from a terminal.** `hawk send office report.pdf photos` puts files and folders in a
  machine's drop folder, `hawk get` fetches them and `hawk files` lists them. They go on where they
  were after a dropped connection.
- **Machines' pages in a terminal.** In `hawk`, `Enter` opens a machine's page: its numbers over the
  last hour, its processes, hardware, programs and activity. `Space` ticks machines, and `s` runs a
  script on them. A terminal is `t` now.
- **Changing machines from a terminal.** On a machine's page in `hawk`: its settings, in plain words
  and with what to heed; power, installing an update, and ending a process. What can't be undone asks
  first.
- **Alerts from a terminal.** A machine's page in `hawk` has its alerts: what it tells you about, by
  which ways, and what happened lately. Ways to be told are added, tested and removed there too. As
  commands, they're `hawk alerts`, `hawk alert`, `hawk ways` and `hawk way`.
- **Adding machines from a terminal.** `hawk add` makes a code, shows the command to install the machine
  with, waits for it, checks its key and puts it in the fleet. `a` does it in the full window.
- **Sharing machines from a terminal.** `hawk share` gives someone a machine, with what they may do and
  for how long, `hawk access` lists who has it, and `hawk unshare` takes it back. A machine's page has
  the same under **Access**.
- **Fleets from a terminal.** `hawk fleet` makes, renames and removes them, and sets something for all the
  machines in one, such as `terminals=on`. `hawk move`, `rename` and `remove` are for one machine.
- **Groups from a terminal.** `hawk group` makes them, changes them, and puts people in them or takes
  them out; `hawk groups` lists them. `hawk proposals` shows the large changes that wait for a second
  person, and `hawk agree` and `hawk refuse` settle them. `f` has all of it in the full window.
- **Fixed on Windows:** no PC could be added with a setup file for many machines. An install that
  failed midway, as it did with `hawk-setup`'s window open since the last one, left the agent
  stopped: now it runs again whatever happens.
  Setup's window stayed empty when another account's password allowed it, as on a PC whose
  user isn't an administrator. It also said the relay's key wasn't checked, on a PC
  that had it pinned.
- **What waits at a PC to be accepted** is in plain words in `hawk-setup`'s window, and shows up
  while that's open. Someone whose terminal is taken away reads that, not that it comes back.
  What was taken back before it counted isn't listed as waiting any more.
- **Who may do what, in one table.** A fleet's page has tabs now, and **People** is a table of
  people by machines: press a cell to see why someone may do something, change it or take it
  back. **Share with someone** covers several machines at once. In the dashboard and the app.
- **What someone may do is a short list in plain words**, from *Can watch* to *Full control* and
  *Everything*. The ticks for each thing are under *Custom*.
- **A new app** for Windows, Linux and Android, in place of the desktop app. It isn't a web
  page any more: it draws the screen with the graphics card, keeps you signed in with the
  system's own store for secrets, and does everything the dashboard does except passkeys.
  On Windows it installs without an administrator. It **updates itself**: it tells you, or
  fetches the new version as you work and installs it when you close the app. It takes a
  self-signed relay's pin too. **Uninstall the old one first:** nothing is moved over, and it
  can't update itself to the new one. **On Android** it's an APK in each release, for Android 8
  or later; uninstall a test build before the first one. Relays no longer
  let the old app in: a new install leaves `tauri.localhost` out of `HAWK_ALLOWED_ORIGINS`.
  See [Updates](/docs/updates#the-app).
- **One name for each part.** What runs on a machine is now the **agent**,
  `hawk-agent`, on Windows as on Linux: it was `hawk-service` there. *Shell only*
  shares are called *Terminal only*. **On Windows, start over:** uninstall with the
  `hawk-setup` you have, then install with the new one (`install agent` instead of
  `install machine`) and a new code. Nothing is moved over, the config file
  included.
- **Say exactly who may do what.** A share now has a tick for each thing: watching,
  sound, mouse and keyboard, the clipboard, files, terminals, scripts, health, power,
  the config and more, with ready-made sets such as *Can watch* and *Full control* to
  start from. Change one at any time and it applies at once, also to somebody
  connected. In the native app too. Your machines are now in your **fleet**, whose
  signed list of changes they check themselves. **Start over with machines and
  shares:** update the relay, the machines and the app, then enroll each machine with a
  new code and share it again. `view_pull` is gone from the config: tick *Read the
  clipboard* instead. The metric `hawk_relay_views` now has `by="owner"` or
  `by="others"` in place of `role`. See [Sharing](/docs/sharing#what-they-may-do).
- **Say as whom.** Terminals, scripts, files and ending processes are now ticked for each
  of the machine's accounts: the signed-in user, one by its name, any, or System. So a
  share can be for one account only, and a server needs nobody signed in, on Windows as on
  Linux. No password is asked for. Choose the account beside **New shell**, under **Run it
  as** and **Whose files**, in the native app too. **`shell.user` and `--user` are gone:**
  take `user` out of `[[shell]]` on Linux machines, or shells stay off. Share again, and
  make the schedules of Linux machines again. See [As whom](/docs/sharing#as-whom).
- **Fleets and groups.** On the new **Fleets** page, put machines in fleets, and fleets
  inside fleets: a company with its offices. A group lets a team in, all with the same
  ticks, on whole fleets, single machines or both, for good or between two dates. **What
  can they do here?** shows what someone may do on a fleet or a machine, and which group
  it comes from. Before you sign, a sentence says what it comes to. Sharing, adding,
  moving and removing machines, and seeing activity and who is connected, can now be
  given to others, who can never give more than they have. In the native app too.
  **Update the relay and the app together:** older apps can't add machines to this relay.
  See [Fleets and groups](/docs/fleets).
- **Own permissions only.** A machine or a fleet can stop taking permissions from above: a
  director's laptop that the site's team shouldn't reach. Tick it on the fleet's page or in
  the machine's **Sharing** tab, and choose which groups still get in. The owner always
  does, and a site can't keep out those over it. In the native app too. **Update every
  machine first:** an older one stops following its fleet's changes once this is used. See
  [Own permissions only](/docs/fleets#own-permissions-only).
- **Set a relay up for a company.** With *Managed* or *Custom*, setup asks for the company's
  name, its sites and the first administrator's email. That person gets the invite, by
  email too with a mail server, and nobody else can use it. Once they're in, one button
  makes the company's fleet with a fleet for each site. In the native app too, as options
  (`--company`, `--sites`, `--first-admin`), and as variables for containers. See
  [For a company](/docs/relay#for-a-company).
- **Hand a fleet over.** Its owner can offer it to another account, on the top fleet's page
  under **Owner**. Nothing changes until they take it, and the offer can be taken back. You
  keep nothing, or stay as an administrator if you tick it; everyone else keeps their
  access. In the native app too. Update the relay, the app and **every machine first:** an
  older one stops following its fleet's changes once it's offered. See
  [Hand a fleet over](/docs/fleets#hand-a-fleet-over).
- **Settings for a whole fleet.** Turn terminals on for an office, or files off everywhere,
  with one change on the fleet's page. Machines follow within seconds, without a
  restart, and so do changes in the Config tab. **What lets people do more can only be turned
  on at the machine**, unless it's installed with `--loosen-from-afar on` or its file says
  `loosen = "auto"` under `[[remote]]`, so someone in your account can't open a terminal
  where there was none. It takes the new tick *Loosen settings*. In the native app too.
  Update the relay, the machines and the app together. See
  [Settings](/docs/fleets#settings).
- **Time to stop what's wrong.** A machine can wait a day before new access or a looser
  setting counts, or have new access accepted by someone at the machine. Those who could stop it are told, and
  the fleet's page and the machine's Sharing tab list what waits. Choose it when installing,
  with `--new-access wait` or `accept` and `--loosen-from-afar wait`, or in the setup
  window. A fleet can ask it of all its machines. Accept at the machine in the setup window,
  or with `hawk-setup waiting --accept` or `sudo hawk-agent waiting --accept`. Taking access away
  never waits. In the native app too. See [New access](/docs/machine-config#new-access).
- **A second person for large changes.** If your fleet asks for it, a setting that lets
  people do more, access to many machines, or a say in who has access is only proposed until
  somebody else who could do it agrees. They're told, and find it under **Proposed**. The owner
  can go ahead alone after a wait of a day or more, so a fleet never gets stuck. It's off until
  you choose from how many machines, under **Large changes** on your top fleet's page. In the
  native app too. Update the relay, the machines and the app together. See
  [A second person](/docs/fleets#a-second-person).
- **Let people join your relay.** Under **Admin → Joining**, choose who can have an account:
  only who's invited, as before, anyone once you approve them, or anyone. People ask from the
  sign-in page and can say who they are, and they're listed first in the Admin tab for
  whoever may approve. With a mail server you're told that someone waits, and they're told the
  answer. Also `hawk-relay asking`, `approve` and `refuse`, in `hawk-relay manage`, and in the
  native app. **On a relay with a mail server, new and old accounts now have to confirm their
  address before signing in**, except those who run the relay; turn it off there if you'd
  rather not. Update the relay and the app together. See
  [Letting people join](/docs/accounts#letting-people-join).
- **Emails that look like Hawk.** With a button to click, in light and dark, and as plain
  text for those who prefer it. Nothing in them is loaded from anywhere, so opening one
  tells nobody.
- **Limits for each account.** Under **Admin → Limits**, say how many machines an account
  may have, how many it may open at once, and how much bandwidth it gets. None has a limit
  until you set one, and one account can be given its own. In the native app and the
  terminal too. See [Limits](/docs/relay#limits-for-each-account).
- **What those who run a relay see of your machines.** By default, no longer their names,
  which are online, or what's done on them: only accounts, sign-ins and the relay itself. Two
  settings under **Admin → What operators see** show them, for a company's relay say, with a
  list of every machine. Each takes a permission too, and `hawk-relay machines` and
  `activity` follow the settings. **After updating, turn them on if you used Admin → Activity
  to follow machines.** In the native app too. See
  [What operators see](/docs/relay#what-operators-see).
- **Know what those who run a relay see.** Making an account and adding a machine now say
  what they're shown of you and your machines, and what they aren't. In the native app too.
  See [What operators see](/docs/relay#what-operators-see).
- **Add many machines with one setup file.** On a fleet's page, make a file for as many
  machines as you say, until a day you choose, and send it out with whatever installs programs
  on your computers. Each one adds itself, with nothing to type or approve, on Windows and
  Linux. The page says how many it added, and stops it at any time. You choose there whether
  terminals and files can be turned on later for all of them from the dashboard. In the native
  app too. **Update the relay, the app and every machine first:** an older one stops following
  its fleet's changes once there's such a file. See
  [Many machines](/docs/machine#many-machines).
- **Any account, with its password.** A share or a group can let people use only the accounts
  of the computer they know the password of, on a domain too: for terminals, scripts and
  files. The machine checks it, doesn't keep it, and limits wrong ones. In the native app too.
  See [With its password](/docs/sharing#with-its-password).
- **Setup asks what your relay is for.** Private, public or managed fills in its settings,
  which you can keep or go through, and custom asks for each. For scripts and Docker too.
  New relays now also back up their database every day. See
  [What it's for](/docs/relay#what-it-s-for).
- **The relay's settings, without a restart.** Under **Admin**: which addresses may connect, how
  long activity is kept, how often there's a backup and how many are kept, room for scripts'
  results, and alerts to the relay's own network, beside two-factor and what new machines are
  recommended. Each counts at once, and each part has its own permission. The variables
  (`HAWK_DENY_NETWORKS`, `HAWK_AUDIT_RETENTION_DAYS` and the others) still say what they start
  as, until somebody changes them there. Also `hawk-relay settings`, `set` and `unset`, in
  `hawk-relay manage`, and in the native app. Update the relay and the app together. See
  [Settings](/docs/relay#settings).
- **Groups for running the relay.** Instead of one admin, make groups such as a help desk under
  **Admin → Groups** and tick what each may do: invite people, reset their two-factor, see
  everyone's activity, change the settings. Nobody can give more than they have, or act on
  someone who may do more, and somebody can always do everything. Admins are now in
  *Administrators*. Also `hawk-relay groups`, `add-to-group` and `take-out`, in
  `hawk-relay manage`, and in the native app. Update the relay and the app together. See
  [Who runs the relay](/docs/accounts#who-runs-the-relay).
- **Setup recommends safe settings.** Installing starts with little: terminals, files and
  System are off, and nothing can be turned on from afar, unless
  you say what the machine is for. Or choose yourself, and each looser choice says what it lets someone do before
  anything is installed. A relay's admin can recommend stricter settings, never looser, under
  **Admin → New machines**. A machine's Config tab lists what's looser than recommended, with a
  button to set it back; what its fleet decides isn't listed. New when installing: `--system`
  and `--screens`, and `--clipboard` on Windows. In the native app too. See
  [Adding a machine](/docs/machine#3-install-the-agent).
- **A script on many machines.** Write it once on the new **Scripts** page,
  choose the machines, Linux or Windows, and read what they all said in one
  place: what failed first, and those that said the same together. Try it on one
  before the rest, stop it everywhere, or find it again later. It goes only
  where you may open a shell, sealed so the relay can't read it. In the native
  app too. Update the relay, then the machines. See
  [Using a machine](/docs/using#scripts).
- **Scripts on a schedule.** Every night, on some days, once a month or every few
  hours, on as many of your own machines as you choose. They keep the schedule and
  run it by themselves, by their own clock, also with the relay down, and make up
  for a turn they missed while they were off. See when each is next and how it
  went last, on every machine at once, and change, pause or remove it. In the
  native app too. See
  [On a schedule](/docs/using#on-a-schedule).
- **Saved scripts.** Keep a script to use again, on every device you sign in to
  and in the native app. They're encrypted with your own key, so the relay can't
  read them. A browser that's already signed in asks for your password once.
  Update the relay; the machines need no update. See
  [Saved scripts](/docs/using#saved-scripts).
- **Results from machines that are off.** A machine now leaves a copy of how your
  script went on the relay, encrypted so only you can open it. Read last night's
  results in the morning, whatever has been turned off since, in the native app
  too. `HAWK_RESULTS_MB` sets how much each account can keep (64 MB). Update the
  relay, then the machines. See
  [When a machine is off](/docs/using#when-a-machine-is-off).
- **Scripts wait for machines that are off.** Send one to all your machines, and
  those that are off run it once they're back, up to a week later. It waits on the
  relay, encrypted so only that machine can read it, and you can take it back until
  then. In the native app too. Update the relay, then the machines. See
  [When a machine is off](/docs/using#when-a-machine-is-off).
- **All your machines on one page.** The overview now shows every machine's CPU,
  memory and network on one time line, from the last five minutes to ninety
  days, with totals and every disk, the fullest first. Point at a moment to
  compare them. End to end encrypted, without starting any screen capture. In
  the native app too, where it's the first page on a phone. Update the relay;
  the machines need no update. See
  [Analytics](/docs/analytics#all-your-machines-at-once).
- **Tags on machines, and a search.** Name your machines' groups as you like
  (*Office*, *Servers*, *Mum's*), then press a tag or type a few letters to see only
  those, with their own totals and graphs. Your tags are yours: whoever shares
  a machine with you, or has it from you, doesn't see them. In the native app
  too. Update the relay. See [Using a machine](/docs/using#many-machines).
- **Alerts with nothing open.** A machine now watches its own processor, memory,
  disks and temperature and tells you, by email, text message, ntfy, Discord,
  Slack or a webhook; the relay does when one goes offline. Choose who's told
  for each, and which of them only hear that something's up. Set them in Settings
  and on a machine's new **Alerts** tab, in the native app too. Update the relay,
  then the machines. See [Analytics](/docs/analytics#alerts).
- **Alerts on your Android phone with the app closed**, straight from your relay
  with no other service. Turn it on in the app: *Settings*, *Alerts*, *Tell this
  phone*. Update the relay and the app. See
  [Analytics](/docs/analytics#on-an-android-phone).
- **What's in each machine.** A new **Inventory** tab lists its hardware and the
  programs installed on it, with a filter and a way to save them for a
  spreadsheet, in the native app too. Update the machines and the relay's
  dashboard. See [Analytics](/docs/analytics#whats-in-a-machine).
- **Choose the relay's web pages.** Installing a relay now asks which pages it
  serves: the dashboard as before, a new website with what Hawk is and the
  docs, both, or none for the apps only. In a script, `--frontend`; in a
  container, `HAWK_FRONTEND`. Updates keep the choice. See
  [Web pages](/docs/relay#web-pages).
- **A website**, also on [GitHub Pages](https://majvax.github.io/hawk/) with the
  docs and a dashboard that works with any relay that allows it.
- **Files go where you drop them.** Drop files on a PC's screen and they land
  on its desktop, in the open folder or in the program you let go over, instead
  of always in the drop folder. It needs control. Update the machine.
- **Whole folders can be sent**, by dropping them on the screen. They arrive with
  everything in them. Update the machine.
- **Add a machine without copying anything.** *Add machine* saves a setup
  file with the relay's address, its pin and the one-time code. Put it next
  to `hawk-setup.exe` and the setup window offers to use it, naming the relay
  first; in a script, `--setup-file FILE`. Your browser makes the file, so
  the relay still never sees the code.
- **Linux machines install and update like Windows ones.** `sudo ./hawk-setup install agent` gets the agent
  from the releases, checks it and sets it up, in place of `hawk-agent install`. It then looks for new
  versions once a day, and installs one when you press **Update**, or by itself with `--updates auto`. If a
  new one doesn't come up, the one before is put back. Run it once, without options, on the machines
  you have: they stay enrolled.
- **The sound of Linux machines.** You hear what one plays along with its screen, as on Windows, and can
  choose the output it's taken from. It's on unless `enabled = false` under `[[audio]]`, and needs
  PipeWire or PulseAudio there.
- **The clipboard of Linux machines.** Copy and paste text and pictures between you and a machine with
  Hyprland, Sway or a desktop like them, as on Windows, with the same settings.
- **Power for Linux machines.** Lock one, sign out, restart it, turn it off or have it sleep, from the
  dashboard, the app and `hawk power`, as on Windows. Once awake, a Linux machine is back online at once.
- **Linux machines.** Run the new `hawk-agent` on one and it's in your
  machines, encrypted end to end as on Windows: its terminal, and with
  Hyprland, Sway and desktops like them its screen, mouse and keyboard, from
  the dashboard or your phone. Its analytics and processes too, with up to 90
  days of history kept on it. What viewers may do is up to its own config file,
  as on Windows: shells and scripts are off until you turn them on. One command
  installs it as a service, and shells are the signed-in user's or another
  account's, or root's if you allow that. No screen yet on GNOME or
  KDE. Update the relay first. See [Linux machines](/docs/machine#linux-machines).
- **Files on Linux machines.** Send files and whole folders, to servers without a
  screen too, and download from the machine's drop folder, in the native app as well.
  A transfer that was cut off goes on where it stopped. Off until you turn it on, as
  on Windows, and never done as root. See
  [Linux machines](/docs/machine#files).
- **Drop files on the Files tab**, not only on the screen. Folders too.
- **Passkeys can be made in Edge and Chrome.** They refused what the relay
  asked for ("Requested protection policy is inconsistent…"), whatever the
  security key or device. Update the relay; the dashboard and passkeys made
  before are unchanged.
- **The mouse wheel turns by whole notches.** With the page zoomed in, or on
  a scaled display in the native app, one notch reached the PC as less than
  one, which some Windows programs ignore; on Linux it was more than one. It
  also turns what's under the pointer, even right after moving there.
- **Sleep and hibernate** in the Power menu, on PCs that can. Nothing in Hawk
  can wake a PC yet, so they ask for a second click. Update the relay and
  the machine.
- **A PC that went to sleep or lost its network shows as offline**, within a
  minute, instead of staying online in the list. Update the relay.
- **Real client addresses behind a reverse proxy.** Set
  `HAWK_TRUSTED_PROXIES` to your proxy's address and the relay reads the
  client's from `X-Forwarded-For`, for the limit on failed sign-ins, the
  session list and the activity log. Before, everyone behind a proxy shared
  one address, so one person's failed sign-ins blocked them all. With
  several proxies in a row, set `HAWK_PROXY_HOPS` too. The header is ignored
  from anyone else, and nothing changes if neither is set.
- **Limit who can connect, by address.** `HAWK_DENY_NETWORKS` keeps networks
  off the relay altogether, and `HAWK_DASHBOARD_ALLOW_NETWORKS` opens the
  dashboard only to the ones it names; machines still connect from anywhere.
  Whoever is refused is told their address, and the admin sees it in the
  activity log. Behind a reverse proxy, set `HAWK_TRUSTED_PROXIES` first.
- **Limit where your account works.** Settings → Allowed networks: name the
  addresses your account can be used from, and it's refused from anywhere
  else, sessions included. The admin can clear a locked-out user's, and
  `hawk-relay clear-networks <email>` clears them from the terminal.
- **Sign-ins from somewhere new.** When someone signs in to your account from
  an address or browser it hasn't been used with, your other dashboards say
  so, and the relay emails you if it has a mail server. Say it was you, or
  sign out everywhere else in one click. Turn it off under Settings →
  Sessions. Behind a reverse proxy, set `HAWK_TRUSTED_PROXIES` first.
- **Signing in from a network your account doesn't allow says so**, with the
  address, instead of "this account is disabled".
- **Settings' list of sessions follows "Not me: sign out everywhere else"**
  when it's open, instead of still showing the ones just signed out.
- **Trust a browser.** With two-factor on, tick **Trust this browser** when
  signing in and it isn't asked for a code again for 30 days. Only signing in
  is easier: taking control, opening a shell and other sensitive actions
  still ask. See and forget trusted browsers under Settings → Sessions;
  changing your password or your second factors forgets them all. The admin
  can shorten the time, or turn it off, in the Admin tab. Not offered in the
  desktop app.
- **`hawk-setup status` works without an administrator on Windows**, as do
  `--help` and `--version`. Windows took the program for an installer because
  of its name, and refused to start it. Installing, updating and uninstalling
  still need one, and say so in a terminal that isn't elevated.
- **JSON logs for the relay.** `HAWK_LOG_FORMAT=json` writes one JSON object
  per line. In either format, a line about a request now carries its id,
  route and client address, and the account; the id is also in the answer's
  `x-request-id` header. Tokens and codes stay out, even with
  `RUST_LOG=trace`, which used to log the WebSocket traffic.
- **nginx and Caddy examples** in Running the relay → Behind a reverse proxy.
- Behind a proxy that does the TLS, the session cookie is now marked
  `Secure`, going by an `https` `PUBLIC_URL`.
- **Manage the relay from its terminal.** `hawk-relay manage` shows its
  users, PCs, connections, certificate, backups and latest activity on one
  screen. Or use the commands: `hawk-relay status`, `users`, `machines`,
  `activity`, `invite`, `disable`, `enable`, `reset-two-factor`, `backup` and
  `update`, on the relay's own computer or in its container, with `--json`
  for scripts. They do what the Admin tab does and are in the activity log.
  An admin who lost their second factor and recovery codes can get back in
  this way. Only root and the relay's own user can use them. A mistyped
  command is now an error instead of starting a second relay.
- **A guided relay install.** `hawk-setup install relay` without options asks
  for the address, certificate, mail and updates on one screen, and checks
  each answer against the server before anything is installed. With
  `--public-url` it asks nothing, as before.
- **Behind nginx or Caddy, set up for you.** The guided install notices a
  proxy on port 443 and offers to go behind it (`--tls proxy` in a script):
  the relay then listens to this server only, without a certificate, and the
  install ends with the lines to add to the proxy. Caddy gets and renews the
  certificate itself. `hawk-setup status` says whether the proxy passes
  requests on, and its pin. Before, a relay set up this way by hand was taken
  for broken at its next update and rolled back.
- **IPv6 addresses for a relay**, such as `https://[2001:db8::1]`, are
  accepted by `hawk-setup` without a port.
- **The relay gets its own certificate.** With `HAWK_ACME=on` it asks Let's
  Encrypt for one over port 443 and renews it, without certbot, port 80 or a
  restart, and with the same key, so pins stay valid. The guided install
  uses it (`--tls letsencrypt` in a script), and a relay that used certbot
  keeps its key when it's installed again that way. Until the first one
  comes, a self-signed certificate is served, and `hawk-relay status` says
  what's wrong. Works in Docker too.
- **Certificates for relays the internet can't reach.** With the keys to the
  domain's DNS, the relay proves the name is its own there instead of on
  port 443. OVH and Cloudflare are built in; others work through acme.sh's
  scripts or a program of your own. The guided install asks for the keys
  (`--tls letsencrypt --dns FILE` in a script).
- **A docs page on certificates**: which way to get one, and how.
- **Installing the relay again keeps what was set up.** Settings added to
  `relay.env` by hand used to be dropped, and without `--tls` a Let's Encrypt
  certificate was replaced by a self-signed one. Both now stay, and if the
  install fails, for example because Let's Encrypt can't reach the server,
  the relay that was running is started again.
- **Choose which screen you see.** On a machine with several, the menu above
  the picture draws them to scale: click one, or **All displays** for the
  whole desktop, and the picture switches, for everyone watching, without
  reconnecting. The pointer lands on the screen
  shown, and plugging in, moving or resizing a screen is followed live. To
  keep the others private, set `displays.shareable = "primary"` in the
  machine's config. The relay and the machine both need this version.
- **Choose which shell opens.** The arrow beside **New shell** picks Windows
  PowerShell, PowerShell 7 or Command Prompt, in 64 or 32 bits, and
  remembers it for each machine. With `shell.system = true` in the machine's
  config, its owner can also open shells as SYSTEM, even with nobody signed
  in. That's off by default, never available to shares, and can only be
  turned on at the PC. Needs this version on the machine.
- **Shells keep running when you leave.** A dropped connection or a closed tab
  no longer ends a shell and what's running in it. Open the Terminal again,
  from any device on the same account, and it's back with its recent output;
  one open elsewhere moves with **Continue here**. They're kept for 8 hours;
  set `shell.keep_minutes` in the machine's config to change that, or to 0
  for the old behaviour. **Close** still ends one at once. An account can now
  have 4 shells and a machine 8, instead of 2 and 4. The machine and the
  dashboard both need this version.
- **`Shift+Enter` starts a new line in shells**, in PowerShell and in programs
  like Claude Code, instead of running or sending what's typed so far.
- **Very large screens work.** A picture larger than hardware H.264 encoders
  take (4096 pixels a side, 4096 × 2160 in all) is scaled down to fit.
- **Hovering over a machine's screen no longer moves its pointer.** Control
  starts with a click on the screen, as the page says. Before, just passing
  over the picture, or scrolling on it, already went to the machine.
- **Rotated screens work.** A screen turned to portrait gave a black
  picture, and one turned upside down an upside-down picture. Both are now
  shown upright, and the pointer lands where you click.
- **The start of native apps: `client-core/`.** A Rust library with the
  client side of Hawk and no UI: signing in, two-factor codes, the relay
  connection with its key pinned or a public certificate, and the end-to-end
  encryption. It speaks the dashboard's formats, checked by both against the
  same test vectors. Nothing installed uses it yet; `hawk-view`, a
  command-line client, is there to try it.
- **The repository is organised by component.** Each part has its own
  top-level folder and README: `relay/`, `dashboard/`, `machine/` (the
  service, the capture helper and their CMake build), `desktop-app/`,
  `installer/` and `updater/`. Architecture, security design, roadmap and
  releasing moved from the root README to `docs/`. Installed relays,
  machines and apps, and the container image, aren't affected.
  **If you run a relay from a checkout, move its state by hand** before
  starting it again, since git leaves ignored files behind: `src/server/data`
  to `relay/data`, and `src/server/certs` to `relay/certs`. Otherwise it
  starts with an empty database, and a new certificate's key doesn't match
  the pin on enrolled machines. A `HAWK_SERVER_ROOT` without `FRONTEND_DIST`
  now looks for the dashboard in `../dashboard/dist` under it, not
  `frontend/dist`. `src/server/package.json` is gone: use
  `cargo run -p hawk-relay` for `bun run dev:relay`,
  `relay/scripts/generate-dev-cert.sh` for `bun run certs`, and
  `cmake -S machine -B build` for the C++ build.
- **Analytics upgrades.** **Sparklines:** the last five minutes of CPU,
  memory, GPU, network, disk and temperatures over the Analytics charts,
  and CPU and memory in the machine list, kept in the browser per machine
  (bounded, never sent anywhere), each labelled with its current, lowest
  and highest value. **Temperatures** where the machine can read them: the
  hottest ACPI thermal zone for the CPU (through PDH, so nothing waits on
  WMI), and each GPU's from the graphics kernel's adapter data (WDDM 2.4,
  any vendor) or, for an NVIDIA card without it, NVML from System32; both
  loaded at run time, *unavailable* otherwise. They ride in the sealed
  samples as new fields, which older dashboards ignore. **End process**
  in the Processes tab, after a confirmation naming it: for the owner,
  control and dev, elevated, enforced by the relay and checked again by
  the machine; sealed on the input key with its answer back. The machine
  finds the process by PID and start time (a reused PID is never ended),
  runs a share's request as the signed-in user, and refuses PID 0 and 4,
  Windows' own (`csrss`, `wininit`, `smss`, `lsass`, `services`,
  `winlogon`, `svchost`, `dwm`, `fontdrvhost`, System and the like), anything marked critical
  (`ProcessBreakOnTermination`) or protected, and Hawk itself. The
  activity log records **Ended a process** (not which: it's sealed).
  **Alerts** per machine: CPU over a level for a time, memory, a drive's
  free space, temperature, offline. Checked by the dashboard while it's
  open (the relay can't read the numbers), with hysteresis so they don't
  flap; a badge on the machine, a toast, and browser notifications if you
  turn them on. Thresholds stay in the browser.
- **Relay operations.** The relay is easier to run and to watch.
  **Scheduled backups:** set `HAWK_BACKUP_DIR` and it backs the database
  up there every `HAWK_BACKUP_INTERVAL` hours (24), keeping the newest
  `HAWK_BACKUP_KEEP` (7): consistent copies taken while it runs (`VACUUM
  INTO`, without holding anyone up), checked before they get their final
  name, readable by the relay's user only on Linux. They hold password
  hashes and the encrypted two-factor secrets, so treat them like the
  database; the secret key isn't in them. **Metrics:** Prometheus
  `/metrics`, off by default, behind `HAWK_METRICS_TOKEN` (a bearer token)
  or on a listener of its own with `HAWK_METRICS_ADDR`: machines,
  dashboards and views connected, bytes each way, dropped frames,
  requests by route and status, sign-ins, wrong second factors, throttled
  requests, the activity log's queue, the database's size and the
  backups. Nothing in them names an account, a machine or an address.
  **`/readyz`** beside `/healthz`, which is unchanged. **Graceful
  shutdown:** on `SIGTERM` or Ctrl+C the relay drains requests, closes
  machine and dashboard connections as "going away" (both reconnect by
  themselves), writes out the activity log's queue and exits cleanly, all
  within 10 seconds. **Container:** a `Dockerfile` (distroless, non-root,
  with a health check by `hawk-relay healthcheck`) and an example
  `compose.yaml`.
- **Passkeys as a second factor.** Security keys (YubiKey, Titan),
  Windows Hello, Touch ID and phones, beside authenticator apps: add one or
  more in **Settings → Two-factor authentication**, name them, remove them
  (a step-up action, like adding a later one; the first is confirmed with
  the password and comes with recovery codes). Wherever a code is asked
  for, signing in or confirming an action, a passkey answers too and is
  offered first. A passkey counts toward **Require two-factor**, the limit
  of 8 factors, the code lockout (10 wrong answers per 15 minutes per
  account) and the admin's reset. Unlike a code, it can't be phished: the
  browser binds it to the server's domain. Challenges are kept on the
  relay, single-use, for 2 minutes, tied to the account and the session or
  sign-in; a signature counter that goes backwards (a copied key) is
  refused. The activity log says which kind of factor was added, removed
  or used. User verification preferred, no attestation; the checks
  (client data, authenticator data, ES256/EdDSA/RS256 signatures) are the
  relay's own, in pure Rust on `ring`, so no OpenSSL. Where passkeys
  work is set by `HAWK_WEBAUTHN_RP_ID` and `HAWK_WEBAUTHN_ORIGINS`, by
  default the domain of `PUBLIC_URL`; a
  dashboard hosted elsewhere needs to share a parent domain with it. Off
  on a relay reached by IP address, and never offered in the desktop app,
  whose page can't be on the server's domain. A passkey is a second factor
  only: signing in without the password is planned.
- **Activity log.** The relay records who signed in (and who failed to,
  from where), who watched which machine and for how long, when a view
  took control, used a shell or files or pasted a picture (and how much
  shell and file traffic went each way), power actions, Ctrl+Alt+Del,
  config changes, update installs, shares, enrollments and account changes,
  each with the address and browser. Never what was typed, shown or sent:
  the relay can't read it, and no password, code or key is ever kept. A
  machine's **Activity** tab shows its owner everything done on it and a
  shared user only their own; **Settings → Activity** shows your account;
  **Admin → Activity** shows everything. Kept 90 days, set by
  `HAWK_AUDIT_RETENTION_DAYS` (`0` for forever). Writes go through a
  bounded queue and never hold up a login or the stream.
- **Touch and phones.** Fingers on the live view have a mapping of their
  own. **Trackpad** (the default on a phone): drag to move the pointer,
  faster for a quick flick, tap to click, two-finger tap to right-click,
  hold then drag to drag, two fingers to scroll; the machine's pointer is
  drawn over the picture. **Touch** (the default on a tablet): tap where
  you click, drag to drag, hold to right-click, two fingers to scroll.
  Remembered in the browser. **Pinch** zooms the picture on your screen
  (not the machine's), clicks still land where they should, and in
  trackpad mode the picture follows the pointer; **Fit** or a two-finger
  double tap goes back. Watching only, you can still zoom. **Keyboard**
  brings up the phone's keyboard, with a row of Esc, Tab, arrows and Ctrl,
  Alt, Shift and Win held for the next key. The mouse and keyboard work as
  before.
- **Typed text arrives as characters.** What a phone's keyboard types
  reaches the machine as the characters themselves (a new `text` input
  event, sealed like the rest, typed with `KEYEVENTF_UNICODE`), so accents,
  emoji and other scripts come out right whatever the machine's keyboard
  layout. Enter, Tab and Backspace are still real keys. A shortcut made
  with the sticky Ctrl, Alt or Win goes as the modifiers and the
  character, and the machine presses the key that types it in its own
  layout, so `Ctrl` then `a` is `Ctrl+A` on AZERTY too. A machine older
  than this release gets US keys instead, without what no US key types.
- **Sign in remotely.** With nobody signed in, after a restart, a crash
  or a sign-out, the view shows the Windows sign-in screen instead of
  nothing. When the session opens, the view follows it on its own.
  Capture also starts again by itself if `hawk-capture` exits.
- **Power ▾** in the live view: lock, sign out, restart and shut down,
  for control and the owner, after a fresh code. The command is end-to-end
  encrypted like input, so the relay can neither read nor forge it.
- A machine restarting from the dashboard shows as **Restarting**, not
  offline, and the view comes back by itself.
- **Sound.** What the machine plays comes with the picture: WASAPI
  loopback on its default output device, Opus at 96 kbit/s, sealed in the
  stream like the video. It follows a change of output device, keeps
  playing on the lock and sign-in screens, and sends nothing while the
  machine is quiet. **Sound on / off** in the live view; `[[audio]] enabled
  = false` in the machine's config keeps it in the room. Firefox for
  Android, which has no WebCodecs, plays it through MSE as Opus in
  fragmented MP4, like its picture.
- **Sync to sound** in the live view: the picture waits for the sound of
  the same instant, for watching rather than controlling. Off by default,
  remembered in the browser.
- **Sound ▾** lists the machine's output devices; control and the owner
  can choose which one the stream carries (after a fresh code, as with
  power). The choice lasts until the stream stops.
- **Stats** in the live view lays the stream's numbers over the picture:
  bitrate, frames received, decoded and shown, frames dropped or skipped,
  what's waiting in the decoder and how long decoding takes (on the MSE
  fallback, how far playback runs behind instead), the round trip to the
  machine, and the sound's buffer. Remembered in the browser. The round
  trip is a ping the machine echoes back, sent only while the stats show.
- **Config tab** for a machine: its `config.toml` as a form, built from a
  description the machine sends of each setting (type, range, default,
  whether it applies at once). Control can read it; the owner can change
  it after a fresh code. Changes are end-to-end encrypted, checked by the
  machine against the same rules it starts with, and written over the file
  in one piece, comments kept. The clipboard and sound settings apply at
  once (the stream restarts for a moment); the rest when the service next
  starts. Anything that widens what the machine allows (shell, file
  transfer, the drop folder, the relay, the update feed and key) is locked
  by default: a `[[locked]]` list on the machine says which settings the
  dashboard may only read. A change made against a file that was edited
  on the machine meanwhile is refused.
- Fixed: an `[[audio]]` table in the machine's config made the whole file
  fail to parse, turning the clipboard, file transfer, shell and relay
  connection off.
- **Quality ▾** in the live view: Auto, Low (1 Mbit/s, 30 fps), Balanced
  (4), High (8) or Max (16), for control and the owner, for everyone
  watching, until the stream stops. The machine's default is
  `[[stream]] quality` in its config (`auto` unless set), which applies at
  once. The encoder takes a new bitrate without restarting; a new frame
  rate starts it over. The choice is end-to-end encrypted like input, and
  the machine checks the role again.
- **Auto** adapts the bitrate (0.5 to 12 Mbit/s) to the connection: the
  relay measures how long frames take to arrive from the machine and how
  many wait for each viewer, cuts by 30% on congestion and climbs slowly
  once it's clear. The slowest viewer sets the pace. **Stats** shows the
  preset and the bitrate the machine targets.
- **Ctrl+Alt+Del** in the live view, or `Ctrl+Alt+End` on the screen as in
  Remote Desktop: the machine has Windows press it (`SendSAS`), so a
  sign-in screen that asks for Ctrl+Alt+Del can be signed in to remotely,
  and a signed-in machine shows its security options. For control and the
  owner, end-to-end encrypted like input, and the machine checks the role
  again. Windows only takes it from a service when its
  `SoftwareSASGeneration` policy allows that: `hawk-setup install machine`
  turns services on (1, or 3 where ease of access apps already had it)
  and puts the policy back on uninstall. Updates don't change the policy:
  a machine that updates to this release needs `hawk-setup install machine`
  run on it once to allow it. A machine that doesn't allow it says so in
  the live view, with what to change.
- **Clipboard pictures.** Images go both ways, as text does: paste one into
  the machine (**Clipboard ▾**, or `Ctrl+V` on the screen), copy the
  machine's to yours, or in sync mode have every picture copied there come
  to you, under the same roles and modes. They travel as PNG: the machine
  reads `PNG`, `CF_DIBV5` or `CF_DIB` (encoding bitmaps with WIC) and puts a
  pasted picture on as `PNG`, `CF_DIBV5` and `CF_DIB`, so any app can paste
  it. Up to 8 MB of PNG and 8K pixels; a larger one is skipped with a note,
  never cut. When the clipboard holds text as well, the text goes. Pictures
  travel in 64 KB chunks on a channel of their own, with a few in flight at
  a time, so a large one never holds up input or the picture; the relay
  budgets them apart from text. `[[clipboard]] images = false` keeps the
  clipboard to text. A browser that won't put pictures on its clipboard
  (older Firefox) shows the picture to save or copy by hand; one that won't
  hand them over still sends one with `Ctrl+V` on the screen. Older machines
  and dashboards stay text-only.
- **A shorter stream bar.** Clipboard, power, Ctrl+Alt+Del, sound sync and
  output device, quality and the stats overlay are under one **More** menu;
  sound and full screen stay on the bar, and the telemetry gives way first
  when it's narrow, so full screen is always in reach.
- **Alerts:** Save only saves; **Turn all off** is its own button.
- **File transfer and the shell are asked at install**, in the setup window
  and as `hawk-setup install machine --files on|off --shell on|off` (a
  repair without them keeps what's set). `hawk-setup status` shows both.
- Protocol version 11.

## 1.0.0

The first release.

- **Remote desktop through your own relay**, end-to-end encrypted: screen,
  mouse and keyboard, the lock screen and UAC prompts included; clipboard
  sync, file transfer and a shell for `dev` shares, each off unless the
  machine's config allows it.
- **Accounts** by invitation, with TOTP and recovery codes, step-up for
  sensitive actions, email verification and security notices.
- **hawk-setup**, one installer for every part: a window on Windows and a
  CLI everywhere. It installs the machine service (with a preflight that
  checks the relay's pinned key before anything is written), the relay on
  a Linux server (systemd, Let's Encrypt with a stable key), and the
  desktop app.
- **Signed updates** for the machine service, the relay and the app, from
  one release feed, with `notify`, `auto` or `off` per install, `stable`
  and `beta` channels, and rollback when a new version doesn't come up.
  Forks follow their own feed and key with nothing to edit.
- **Desktop app** for Windows and Linux (an AppImage, and a `PKGBUILD` for
  Arch): the dashboard in its own window, signing in to any relay
  that allows it (`HAWK_ALLOWED_ORIGINS`), several relays remembered.
- Machines show their version, and offer an update in the owner's
  dashboard.
- **Analytics and Processes** tabs: CPU (per core), memory, GPU, network
  and disks, live and over 1 hour, 24 hours or 7 days, and every process
  with its CPU and memory. The machine samples itself and keeps the
  history; it's read over the end-to-end encrypted session and never
  stored on the relay. Owners see it; a share sees it only if the owner
  ticked Analytics. Protocol version 2.
