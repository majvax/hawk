# Native app

The app that's to take the place of the [Tauri one](../desktop-app/README.md),
in Flutter, for Android, Windows and Linux (see
[issue #3](https://github.com/majvax/hawk/issues/3)). It isn't released yet.
It signs in, lists your machines, shows one's screen and lets you control it.
On Linux it can't show a screen yet.

![The machines on a phone, and one of them in a wide window](screenshot.png)

| | |
|---|---|
| `lib/` | The screens, in Dart |
| `lib/theme.dart`, `lib/widgets.dart` | The web dashboard's design (`dashboard/src/styles.css`): change them together |
| `test/` | Every screen, against a pretend relay |
| `lib/src/rust/`, `rust/src/frb_generated.rs` | Made by flutter_rust_bridge from `rust/src/api.rs` |
| `rust/` | `hawk-bridge`: [client-core](../client-core/README.md) for Dart, and the video decoders |
| `android/`, `windows/`, `linux/` | Each platform's shell. The first two give the decoder a texture |

Video never goes through Dart. Frames go from the socket to the graphics
card's decoder in Rust (`rust/src/video/`): MediaCodec onto a Surface on
Android, Media Foundation into a shared Direct3D texture on Windows. Flutter
only draws the texture.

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

## Not there yet

The session isn't kept (there's no keychain), so you sign in each time.
Neither are the owner's keys of shared PCs, so the relay is trusted about who
owns those. No sound, clipboard, files, terminal or choice of display, and the
rest is still the web dashboard's.
