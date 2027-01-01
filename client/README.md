# Client

`hawk-client` is the client side of Hawk with no UI, in Rust: what the native
apps for Android, Windows, Linux and later iPhone will share (see
[issue #3](https://github.com/majvax/hawk/issues/3)). It signs in, talks to
the relay, does the end-to-end encryption, and hands over H.264 access units
and Opus packets. Decoding and drawing them is the app's job.

| | |
|---|---|
| `src/api.rs` | The relay's HTTP API: sign-in, second factors, the session |
| `src/account.rs` | What a password turns into, and the identity key |
| `src/trust.rs` | Whether a machine's key is the one its owner vouched for |
| `src/session.rs` | One encrypted view: the key exchange, frames, sealed messages |
| `src/client.rs` | The connection and its view, kept up across dropped links: what an app talks to |
| `src/socket.rs`, `src/view.rs` | One connection, and what to do with its events |
| `src/tls.rs` | Public certificates, or a pinned key |
| `src/relay_pages/` | Running a relay from a terminal: what's asked of it, and its pages, for `hawk-relay manage` and `hawk relay`, with the feature `relay-pages` |
| `src/files.rs` | Files to and from a machine, picked up after a dropped link, with the feature `files` |
| `src/vault.rs` | Secrets in the system's keyring, with the feature `vault` |

How the encryption works is in [docs/003-encryption.md](../docs/003-encryption.md).

What an app using it has to do itself:

- keep the session token and the identity key in the OS keychain (`vault`, on
  Linux and Windows);
- keep each owner's key the first time it's seen (`News::OwnerSeen`), and
  pass it back from then on (`Settings::owners`);
- take the news as it comes, and show an open view as stale while it's
  `Reconnecting`: what's typed then is dropped, never sent late;
- warn before using a relay over `http://` (`RelayAddress::is_encrypted`).

Not there yet: creating accounts' second factors, passkeys, and enrolling and
sharing machines. Accounts from before end-to-end
encryption have to sign in with the web dashboard once first.

## Try it

Lists your machines, or records one for a few seconds and types on it:

```sh
cargo run -p hawk-client --example hawk-view -- relay.example.com
cargo run -p hawk-client --example hawk-view -- relay.example.com "My PC" --record out.h264 --type hello
ffplay out.h264
```

With no machine at hand, the `fake-machine` example enrolls a pretend one that
plays a video and prints what's typed on it, and removes it when stopped. It
says it has two displays and takes a quality, though the video stays the same:

```sh
ffmpeg -f lavfi -i testsrc2=size=1920x1080:rate=60 -t 8 -c:v libx264 -profile:v main \
  -preset veryfast -tune zerolatency -pix_fmt yuv420p -x264-params keyint=60:aud=1:repeat-headers=1 test.h264
HAWK_EMAIL=… HAWK_PASSWORD=… cargo run -p hawk-client --example fake-machine -- relay.example.com test.h264
```

`--code CODE` joins with a code from *Add machine* instead, as a real machine does. It
then needs no account, and stays in the list when it's stopped.

`--sound FILE` plays sound too (the file's format is in the example), and
`--files FOLDER` lets files be sent to that folder and fetched from it.

For a relay with a self-signed certificate, add `--pin` with the pin it
prints when it starts.

## Test

```sh
cargo test -p hawk-client
```

Two tests go through a real relay, with a stand-in for the machine:

```sh
cargo build -p hawk-relay
HAWK_RELAY_BIN=target/debug/hawk-relay cargo test -p hawk-client -- --include-ignored
```

`tests/vectors.json` holds messages made by the dashboard's own code. Both
this crate and the dashboard (`bun test`) are checked against it, so neither
can drift from the other unnoticed. After changing a format on purpose, make
it again with `bun client/tests/make-vectors.ts`.

`tests/fleet.json` holds lists of changes to a fleet and what each comes to, written
by hand in `tests/make-fleet.ts`. `src/fleet.rs`, the dashboard's `fleet.ts` and the
Windows agent's `fleet.cpp` have to agree on all of them.
