# App

Hawk's app for Windows, Linux and Android, in Flutter. Everything the web
dashboard does, it does too, except passkeys. It signs in and stays signed in, lists your machines and adds new ones, shows one's screen with
its sound and lets you control it, opens terminals on it, and sends and fetches
files.

![The machines on a phone, and one of them in a wide window](screenshot.png)

<img src="terminal.png" width="300" alt="A terminal on a phone, with a row of extra keys above its keyboard">

| | |
|---|---|
| `lib/` | The screens, in Dart |
| `lib/theme.dart`, `lib/widgets.dart` | The web dashboard's design (`dashboard/src/styles.css`): change them together |
| `lib/shells.dart` | The terminal's shells, as in `dashboard/src/shell/`: change them together |
| `lib/files_pane.dart`, `lib/local_files.dart` | The drop folder and its transfers, as in `dashboard/src/pages/FilesPanel.tsx`; the system's file dialogs |
| `lib/scripts_page.dart`, `lib/scripts.dart`, `lib/script_results.dart`, `lib/schedules.dart`, `lib/saved_scripts.dart` | A script on many machines, now or on a schedule, and those to use again, as in `dashboard/src/pages/Scripts.tsx` and `dashboard/src/scripts/`: change them together |
| `lib/activity.dart`, `lib/sharing.dart`, `lib/machine_settings.dart` | A machine's tabs, as in `dashboard/src/activity.ts` and `dashboard/src/pages/MachineAccess.tsx`: change them together |
| `lib/live_tabs.dart`, `lib/metrics.dart`, `lib/machine_config.dart` | Those that need a connection, as in `dashboard/src/analytics/` and `dashboard/src/machineConfig.ts`: change them together |
| `lib/picture_clipboard.dart`, `linux/runner/clipboard_channel.cc`, `windows/runner/picture_clipboard.cpp`, `Pictures.kt`, `rust/src/pictures.rs` | Pictures on the clipboard |
| `lib/full_screen.dart`, `linux/runner/window_channel.cc`, `windows/runner/flutter_window.cpp` | Filling the screen |
| `lib/notifications.dart`, `linux/runner/notification_channel.cc`, `windows/runner/notifications.cpp`, `Notifications.kt` | The system's notifications |
| `lib/machine_alerts.dart` | What a machine tells with no app open, and by which ways, as in `dashboard/src/analytics/machineAlerts.ts` |
| `lib/inventory.dart` | What's in a machine, as in `dashboard/src/analytics/inventory.ts` |
| `lib/phone_alerts.dart` | Alerts on an Android phone with the app closed: `AlertsService.kt` listens, through `rust/src/listen.rs` |
| `lib/alerts.dart`, `lib/alert_watch.dart` | What's worth a warning, as in `dashboard/src/analytics/alerts.ts` and `useAlerts.ts`: change them together |
| `lib/add_machine.dart`, `lib/enrollment.dart` | Adding a machine, as in `dashboard/src/pages/Machines.tsx` and `dashboard/src/setupFile.ts`: change them together |
| `lib/admin_page.dart` | The relay's accounts, for its admin, as in `dashboard/src/pages/Admin.tsx`: change them together |
| `lib/settings_page.dart`, `lib/two_factor.dart`, `lib/banners.dart` | The account, as in `dashboard/src/pages/Settings.tsx`, `TwoFactor.tsx` and `SignIns.tsx`: change them together |
| `lib/app_updates.dart`, `rust/src/update.rs` | The app's own updates, from the [release feed](../updater/README.md) |
| `Updates.kt` | Installing one on Android |
| `linux/packaging/`, `windows/installer.nsi`, `windows/package.ps1` | The AppImage and archive, and the installer |
| `lib/kept.dart` | What's kept between runs |
| `test/` | Every screen, against a pretend relay |
| `lib/src/rust/`, `rust/src/frb_generated.rs` | Made by flutter_rust_bridge from `rust/src/api.rs` |
| `rust/` | `hawk-bridge`: [client](../client/README.md) for Dart, the video decoders and the sound |
| `android/`, `windows/`, `linux/` | Each platform's shell, which gives the decoder a texture |

Video never goes through Dart. Frames go from the socket to the graphics
card's decoder in Rust (`rust/src/video/`): MediaCodec onto a Surface on
Android, Media Foundation into a shared Direct3D texture on Windows. Flutter
only draws the texture.

On Linux it's the system's FFmpeg (4 to 9), on the processor for now, and
Flutter copies the pixels. Without FFmpeg, the app says to install it.

## Adding a machine

![Adding a machine: the one-time code, the setup file, and the same values to enter by hand](add-machine.png)

*Add machine* makes a code that works once, for an hour. Save the setup file and put it beside `hawk-setup.exe` on the
machine, or enter the values there yourself.

The code is made on your device and the relay never gets it. Once the machine connects, the app checks the machine's key against
the code and vouches for it with your account's key; before that, nobody can watch it. The app remembers the code for a
week, so it doesn't have to stay open meanwhile. If the key doesn't match, it says so and doesn't vouch for it.

With two-factor on, making the code and vouching for the machine each need a fresh code from your authenticator, unless you
gave one in the last five minutes.

## The overview

![Every machine at a glance: totals, then a lane for each one with its processor, memory and network over the last hour, and their disks](overview.png)

Every machine's processor, memory and network on one stretch of time, from the last five minutes to 90 days, and all
their disks, the fullest first. Point at a chart, or hold a finger on it, to read every machine at that moment. Press a
machine to open its page.

<img src="overview-phone.png" alt="The same on a phone: small totals, then each machine with its charts and a button to connect" width="300">

The numbers come from the machines themselves, end to end encrypted, and none of them captures its screen for it. They
are only asked while the overview is in sight: not behind another page, nor with the app in the background. It needs a
relay that can pass them on; with an older one, the machines are listed without their numbers.

## Many machines

<img src="tags-phone.png" alt="A search field and the tags in use, above the overview" width="300">

A tag groups machines; add one under a machine's name. Press a tag above the list to see only the machines that have
it, or type to look for names, owners and tags: the overview's totals and charts are then theirs. Your tags are the
same here and in the dashboard, and nobody you share machines with sees them. An older relay doesn't keep any.

## A machine's page

| Tab | What it's for |
| --- | --- |
| Analytics | Its processor, memory, graphics card, network, disks and temperatures, live or up to 90 days back |
| Processes | What runs on it, and ending one of them |
| Inventory | What it's made of and what's installed on it, to look through or save for a spreadsheet |
| Config | Its settings, to see or change |
| Activity | What happened on it: views, shells, files, power, shares. Pick what kind and how far back |
| Sharing | Who else gets in, for how long, and to do what. For its owner |
| Machine | Its name, its key's fingerprint, and removing it. For its owner |

<img src="inventory-tab.png" width="300" alt="A machine's Inventory tab on a phone: its model, system, processor, memory, graphics card and disks">

![A machine's analytics: charts of its processor and memory, and small ones of everything else](analytics.png)

The first three come from the machine itself, over a connection to it like the screen's, so whoever else has access sees
you watching. With a share for one visit, the app asks before it uses that up. Touch a chart, or point at it, to read
what was then.

<img src="processes.png" width="300" alt="The processes of a machine on a phone, with what each uses and a way to end it">

![A machine's config: each setting with what it does, one of them changed and not saved yet](config.png)

### Sharing

![Sharing a machine: two people with what each may do, and the form to add someone](sharing.png)

Tick what they may do, or press a ready-made set to start from. The app signs each share, and taking one back, into your
fleet's list of changes with your account's key. The machine checks that itself, so the relay can't
let anyone in. The first time you share with someone, the app keeps their key. If the relay later gives another one,
nothing is signed until you've compared fingerprints with them and confirmed it.

The relay asks for a fresh two-factor code before it changes any of this, if you have two-factor on.

<img src="activity.png" width="300" alt="A machine's activity on a phone: a view that ended, how long it took and how much was downloaded">

## Alerts and updates

<img src="alerts.png" width="600" alt="Setting what to be warned about, and a warning that the processor is busy">

*Alerts* in *Settings* has the ways to tell you about your machines with the app closed (email, ntfy, Discord, Slack, a
webhook), and a machine's *Alerts* tab what each one tells. The machine checks that by itself, and the relay passes it on.

<img src="alerts-tab.png" width="300" alt="A machine's Alerts tab on a phone: offline for five minutes and a busy processor tell the phone">

On an Android phone, *Tell this phone* makes it one of those ways. A foreground service then keeps a connection to the
relay (`/v1/alerts`), with a token that's only good for that, and starts again with the phone.

*Set up* at the end of that tab, or *Alerts* on a machine that's shared with you, sets what this app warns of itself: a busy processor, memory or a disk nearly full, too hot, or
offline. They're checked while the app is open. Offline is checked for every machine; the rest only for the one you're
connected to, or whose Analytics, Processes or Config you have open, since only you can read its numbers. The rules are
this device's own, and logging out forgets them.

*Also as this device's notifications* shows them outside the app too, for every machine; pressing one opens the
machine's page. Android asks if Hawk may. It also cuts the app off a few seconds after you leave it: what happens then is
told when you're back.

When one of your machines has an update ready, its page has *Update to* and the version. The machine checks the release's
signature, installs it and restarts its service.

## Settings

![The settings: the accent color, the identity key, second factors and the sessions signed in](account.png)

*Settings* is about your account: its second factors and recovery codes, who's signed in, where it may be used from,
its password and its activity. A phone has *Log out* there too. The accent color is this device's own.

Passkeys can't be made or used in the app: they need the web dashboard. An authenticator app and recovery codes work in
both.

When someone signs in to your account from somewhere new, the app asks if it was you. *Not me* signs out everything
else.

<img src="sign-in-alert.png" width="300" alt="The app asking about a sign-in from a new address and browser, with a button for each answer">

## Admin

![The admin's page: invites, the two-factor policy and the accounts](admin.png)

The relay's admin also has *Admin*: links to invite people, who has an account, whether everyone needs two-factor, and
what happened on the relay. It doesn't give access to anyone's machines.

An invite link opens in a browser, or paste it in the app: *I have an invite* when signing in.

## Touch

A bar under the screen sets how your fingers drive the machine, as in the web
dashboard, and the app remembers it:

- **Trackpad**, the default on a phone: the whole screen is a laptop's touchpad.
  Drag to move the pointer, tap to click, tap with two fingers to right-click,
  hold then drag to drag, and drag two fingers to scroll.
- **Touch**, the default on a tablet: tap to click there, drag to drag, hold to
  right-click, and drag two fingers to scroll.

Pinch to zoom into the picture, on your side only. *Fit*, or a double tap with
two fingers, zooms back out.

*Keyboard* brings up the phone's keyboard, with a row of the keys it lacks.
`Ctrl`, `Alt`, `Shift` and `Win` stay held for the next key: `Ctrl` then `c` is
Ctrl+C. Tapped twice, one is pressed on its own.

<img src="touch.png" width="300" alt="The machine's screen zoomed in on a phone, its pointer drawn, with the row of extra keys above the phone's keyboard">

## Displays

With more than one display on the machine, *Choose the display* in the More menu
draws them where they sit, to pick one or all in one picture. It needs control,
and changes what everyone watching sees.

<img src="displays.png" width="300" alt="Two displays to pick from: a tall one on the left, and the wide one being shown">

## Quality

*Quality* in the More menu sets what the stream is encoded at: Auto, which
follows the connection, or a fixed one from Low to Max. It needs control, and
changes for everyone watching.

## Power

*Power* in the More menu locks the machine, signs out, restarts it, shuts it down or
puts it to sleep, where it can, and presses Ctrl+Alt+Del. It needs control, and
what closes apps or leaves the machine off asks first. With a keyboard,
**Ctrl+Alt+End** presses Ctrl+Alt+Del on the machine.

<img src="power.png" width="300" alt="The power menu: Send Ctrl+Alt+Del, Lock, Sign out, Sleep, Restart, Shut down">

## Sound

The machine's sound plays with its screen, unless you turn it off with the button in
the bar; the app remembers that. A phone is silent while the app is in the
background, and its volume keys set how loud it is.

It's Opus, decoded by libopus (built with the app) and played through AAudio on
Android, WASAPI on Windows and ALSA on Linux, which PipeWire and PulseAudio
answer for (`rust/src/sound/`). It keeps 80 ms ready for when the network is
late, like the dashboard's default mode, so it can be a little behind the
picture.

If the machine has several outputs, such as speakers and a headset, *Sound output* in the ⋮ menu picks the one you hear.
It's the same for everyone watching, and picking one needs control.

<img src="outputs.png" width="300" alt="The outputs of a machine: its default, its speakers and a headset">

## Full screen

The button in the bar, or *Full screen* in the ⋮ menu on a phone, fills the screen with the app. The bar stays, with
the way out of it. Leaving the machine ends it too.

## Clipboard

Text and pictures go both ways, by the same rules as in the dashboard: the machine's config
says who may read its clipboard, and pasting needs control.

- **Ctrl+V** on the screen puts your clipboard on the machine's, then pastes it
  there. Without a keyboard: More → *Paste my clipboard*.
- **More → Copy the machine's clipboard to mine** reads it once. If the machine's
  owner chose `sync`, every copy made there reaches yours by itself.

<img src="more.png" width="560" alt="The More menu at the end of the bar: Paste my clipboard, Copy the machine's clipboard to mine, Sound output and Power">

At most 256 KB of text, or a picture of 8 MB as PNG and 8K. A picture goes if there's no text with it, and only if
`clipboard.images` is on in the machine's config. Other kinds of picture on your clipboard are turned into PNG first.

## Files

*Files* in the bar (in the More menu on a phone) shows the machine's drop folder, as
in the dashboard: files you send land there, and whatever is in it can be
fetched. The machine's config must allow it, and it asks for a code if you have
two-factor on.

<img src="files.png" width="300" alt="Files on a phone: a download at 33%, one sent, one that failed with a Retry button, and the machine's drop folder">

You choose what to send and where to save in the system's own dialogs, so on
Android the app needs no access to your files. Two go each way at a time, and
each is checked once whole. If the view drops, they go on where they were when
it's back. Leaving the view gives them up, and removes what was only partly
fetched.

On a computer, files dropped on the machine's screen go where you let go: its
desktop, an open folder, or a program that takes files. The machine's pointer
follows yours while you drag. If they can't go there, the app says why and they
stay in the drop folder, where files dropped on the rest of the view go too, and
all of them on a machine whose Hawk is older than this.

Whole folders go too, and arrive under their name with everything in them. Links
to files are sent as the files; links to folders, and broken ones, are left out,
and *Files* says how many. *Files* doesn't list folders, so they can't be fetched
back.

<img src="drop.png" width="300" alt="FAKE-PC's screen just after a folder and a file were dropped on it, with the words: Sending 2 items there.">

The files go from the disk to the socket in Rust (`rust/src/files.rs`).

## Making an account

*I have an invite* on the first page takes the link the relay's admin sent, or the one a new relay prints in its log for
its first account. The link has the relay's address in it.

<img src="sign-up.png" width="300" alt="Creating an account: email, password and password again">

*Join without one* asks the relay at the address above whether people can have an account
without an invite. If somebody has to approve it, the page says so, and what comes next.

<img src="ask-to-join.png" width="300" alt="Asking for an account: email, password twice, and who you are, for whoever approves it">

## Staying signed in

A session lasts 30 days, as in the dashboard. The app keeps it, with the
account's key, in the system's store for secrets: the Keystore on Android, a
file encrypted for your Windows account, or the keyring on Linux (GNOME
Keyring, KWallet...). The password isn't kept. On Linux without a keyring the
app says so, and you sign in each time.

Whoever can use your unlocked phone or computer can open the app as you, as
with a browser signed in to the dashboard. Taking control of a machine and opening
a shell still ask for a code if you have two-factor on. For a device you lost,
end its session from the dashboard: Settings → Sessions.

The keys of people who share a machine with you are kept as well, when first seen.
If one isn't the same later, the app refuses that machine: the person may have a new
key, or someone may be posing as them. As in the dashboard, there's no way yet
to accept a new one.

## The terminal

The same shells as in the dashboard: they go on for a while after you leave,
and one started on the machine can be continued on the phone. On a phone, a row
above the keyboard has the keys it lacks; Ctrl and Alt there are for the next
key only.

It's drawn by [xterm_plus](https://pub.dev/packages/xterm_plus), which sees all
that's typed. So its version is pinned: read what changed before moving it.

## Build

It needs Flutter 3.50 and Rust; for Android also Java 17 or 21, the Android
SDK with its NDK, CMake, and
`rustup target add aarch64-linux-android x86_64-linux-android`. The Android app
needs Android 8 or later.

```sh
flutter run --release                                             # on the device plugged in
flutter build apk --release --target-platform android-arm64
flutter build windows --release                                   # on Windows, with Visual Studio's C++ tools
flutter build linux --release                                     # with clang, cmake, ninja, and GTK 3's and ALSA's headers
```

CI builds all three, and keeps the packages with each run to download and try. The APK is signed with another key each
time, so uninstall the last one first.

`flutter test` checks the screens. To look at them too:

```sh
flutter test --update-goldens --dart-define=PICTURES=/tmp/hawk-pictures
```

After changing `rust/src/api.rs`:

```sh
cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked
flutter_rust_bridge_codegen generate
```

## Its own updates

![The app says that a new version is out, and has its settings for updates below](../dashboard/docs/images/app-updates.png)

`rust/src/update.rs` finds, checks and fetches a release with [hawk-update](../updater/README.md), as every other part
does. Then the AppImage is replaced by the new one, or the installer runs again, which waits for the app to close. Both
only ever need the person's own rights. On Android, `Updates.kt` hands the fetched APK to the system, which checks that
it's signed with the key the app has. From a package or a folder, the app only says that there's a new version.

## The numbers above the picture

In a wide window:

![The bar: the machine's name, the numbers, then buttons for Escape, Windows, the sound, the terminal, the files and More](bar.png)

- **fps**: pictures shown, out of those received, in the last second.
- **decode**: from a frame being decrypted to its picture being handed to Flutter.
- **round trip**: to the machine and back, through the relay.
- **sound**: how much is queued ahead of what you hear. Not there while the machine
  is quiet.

None is the whole delay, from the machine's screen to this one. To compare that
with another way in, run a millisecond clock on the machine, and film its screen
and the app's together.

On Linux it was measured in December 2026, from a pretend machine sending a picture
to the compositor showing it, relay included: 1080p60 at 12 Mbit/s, on an
i7-1360P with a 60 Hz output, about 140 pictures each.

| | Median | 95% within |
|---|---|---|
| This app | 21-22 ms | 38-41 ms |
| The Tauri app it replaced (WebKitGTK) | 95-102 ms | 111-116 ms |
| The web dashboard in Chromium | 17 ms | 28-30 ms |

On Windows it's still to measure.

## Not there yet

Still only in the web dashboard: passkeys. In full screen, the system's own shortcuts,
such as Alt+Tab, stay with this computer.
