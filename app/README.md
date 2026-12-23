# Native app

The app that's to take the place of the [Tauri one](../desktop-app/README.md),
in Flutter, for Android and Windows first (see
[issue #3](https://github.com/majvax/hawk/issues/3)). It's a prototype, to
find out whether video is quick enough this way: it signs in, lists your PCs,
shows one and lets you control it.

| | |
|---|---|
| `lib/` | The screens, in Dart |
| `lib/src/rust/`, `rust/src/frb_generated.rs` | Made by flutter_rust_bridge from `rust/src/api.rs` |
| `rust/` | `hawk-bridge`: [client-core](../client-core/README.md) for Dart, and the video decoders |
| `android/`, `windows/` | Each platform's shell, which gives the decoder a texture |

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
```

CI builds both, and keeps them with each run to download and try.

After changing `rust/src/api.rs`:

```sh
cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked
flutter_rust_bridge_codegen generate
```

## The numbers in the corner

- **fps**: pictures shown, out of those received, in the last second.
- **decode**: from a frame being decrypted to its picture being handed to Flutter.
- **round trip**: to the PC and back, through the relay.

None is the whole delay, from the PC's screen to this one. To compare that
with the Tauri app, run a millisecond clock on the PC, and film its screen
and the app's together.

## Not there yet

The session isn't kept (there's no keychain), so you sign in each time.
Neither are the owner's keys of shared PCs, so the relay is trusted about who
owns those. No sound, clipboard, files, terminal or choice of screen, and the
rest is still the web dashboard's.
