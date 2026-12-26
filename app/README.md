# Native app

The app that's to take the place of the [Tauri one](../desktop-app/README.md),
in Flutter, for Android, Windows and Linux (see
[issue #3](https://github.com/majvax/hawk/issues/3)). It isn't released yet.
It signs in and stays signed in, lists your machines, shows one's screen and lets you control it,
and opens terminals on it.

![The machines on a phone, and one of them in a wide window](screenshot.png)

<img src="terminal.png" width="300" alt="A terminal on a phone, with a row of extra keys above its keyboard">

| | |
|---|---|
| `lib/` | The screens, in Dart |
| `lib/theme.dart`, `lib/widgets.dart` | The web dashboard's design (`dashboard/src/styles.css`): change them together |
| `lib/shells.dart` | The terminal's shells, as in `dashboard/src/shell/`: change them together |
| `lib/kept.dart` | What's kept between runs |
| `test/` | Every screen, against a pretend relay |
| `lib/src/rust/`, `rust/src/frb_generated.rs` | Made by flutter_rust_bridge from `rust/src/api.rs` |
| `rust/` | `hawk-bridge`: [client-core](../client-core/README.md) for Dart, and the video decoders |
| `android/`, `windows/`, `linux/` | Each platform's shell, which gives the decoder a texture |

Video never goes through Dart. Frames go from the socket to the graphics
card's decoder in Rust (`rust/src/video/`): MediaCodec onto a Surface on
Android, Media Foundation into a shared Direct3D texture on Windows. Flutter
only draws the texture.

On Linux it's the system's FFmpeg (4 to 9), on the processor for now, and
Flutter copies the pixels. Without FFmpeg, the app says to install it.

## Staying signed in

A session lasts 30 days, as in the dashboard. The app keeps it, with the
account's key, in the system's store for secrets: the Keystore on Android, a
file encrypted for your Windows account, or the keyring on Linux (GNOME
Keyring, KWallet...). The password isn't kept. On Linux without a keyring the
app says so, and you sign in each time.

Whoever can use your unlocked phone or computer can open the app as you, as
with a browser signed in to the dashboard. Taking control of a PC and opening
a shell still ask for a code if you have two-factor on. For a device you lost,
end its session from the dashboard: Settings → Sessions.

The keys of people who share a PC with you are kept as well, when first seen.
If one isn't the same later, the app refuses that PC: the person may have a new
key, or someone may be posing as them. As in the dashboard, there's no way yet
to accept a new one.

## The terminal

The same shells as in the dashboard: they go on for a while after you leave,
and one started on the PC can be continued on the phone. On a phone, a row
above the keyboard has the keys it lacks; Ctrl and Alt there are for the next
key only.

It's drawn by [xterm_plus](https://pub.dev/packages/xterm_plus), which sees all
that's typed. So its version is pinned: read what changed before moving it.

## Build

It needs Flutter 3.50 and Rust; for Android also Java 17 or 21, the Android
SDK, and `rustup target add aarch64-linux-android x86_64-linux-android`.

```sh
flutter run --release                                             # on the device plugged in
flutter build apk --release --target-platform android-arm64
flutter build windows --release                                   # on Windows, with Visual Studio's C++ tools
flutter build linux --release                                     # with clang, cmake, ninja and GTK 3's headers
```

CI builds all three, and keeps them with each run to download and try.

`flutter test` checks the screens. To look at them too:

```sh
flutter test --update-goldens --dart-define=PICTURES=/tmp/hawk-pictures
```

After changing `rust/src/api.rs`:

```sh
cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked
flutter_rust_bridge_codegen generate
```

## The numbers above the picture

In a wide window:

- **fps**: pictures shown, out of those received, in the last second.
- **decode**: from a frame being decrypted to its picture being handed to Flutter.
- **round trip**: to the PC and back, through the relay.

None is the whole delay, from the PC's screen to this one. To compare that
with the Tauri app, run a millisecond clock on the PC, and film its screen
and the app's together.

On Linux it was measured in December 2026, from a pretend PC sending a picture
to the compositor showing it, relay included: 1080p60 at 12 Mbit/s, on an
i7-1360P with a 60 Hz output, about 140 pictures each.

| | Median | 95% within |
|---|---|---|
| This app | 21-22 ms | 38-41 ms |
| The Tauri app (WebKitGTK) | 95-102 ms | 111-116 ms |
| The web dashboard in Chromium | 17 ms | 28-30 ms |

On Windows the Tauri app runs on Chromium's engine, so expect it to be nearer
the last line there. That's still to measure.

## Not there yet

No sound, clipboard, files or choice of display, and the rest is still the web
dashboard's.
