# Agent for Linux

`hawk-agent` makes a Linux computer a Hawk machine: its terminal, its
files, how busy it is, and its screen on desktops that allow it. It's a system service, and
what it starts for viewers is the signed-in user's. How to install it is in
`/docs/machine` in the dashboard
([dashboard/docs/03-machine.md](../../dashboard/docs/03-machine.md)).

To the relay and the viewers it's what `agent/windows/service` is on Windows: it
proves its own key, lets in only who the owner signed for, and seals what it
sends. `src/access.rs`, `src/hub.rs`, `src/shells.rs` and `src/config.rs` mirror
`agent/windows/service/e2e.cpp`, `shell.cpp` and `config.cpp`: change them together.
What each share may do, and what's on by default, is the same on both.

| File | |
|---|---|
| `src/unix.rs` | The commands. |
| `src/service.rs`, `hawk-agent.service` | Installing it, and removing it. `hawk-setup` fetches it and has it do that ([setup/](../../setup/README.md)). |
| `src/updater.rs` | Newer versions, through `hawk-setup`. As in `agent/windows/service/updater.cpp`: change them together. |
| `src/account.rs` | Who is signed in, and starting programs as them. |
| `src/state.rs` | This machine's key and what it remembers, on disk. |
| `src/config.rs` | What its owner allows (`config.toml`), and changing it from the dashboard. |
| `src/access.rs` | Who the owner's signatures let in. |
| `src/sign_in.rs` | An account's name and password, checked by `su`. As in `agent/windows/service/sign_in.cpp`: change them together. |
| `src/hub.rs` | The viewers here now, and the encryption with each. |
| `src/shells.rs`, `pty.rs`, `history.rs` | The shells. |
| `src/scripts.rs` | Scripts sent to it, and what they printed. As in `agent/windows/service/scripts.cpp`: change them together. |
| `src/waiting.rs` | Scripts left for it while it was off. As in `agent/windows/service/waiting.cpp`: change them together. |
| `src/schedule.rs` | When those that run by themselves are due. As in `agent/windows/service/schedule.hpp`. |
| `src/helper.rs` | This program again, as whoever is signed in, for what is theirs. |
| `src/transfers.rs`, `files.rs` | Files sent to it and fetched, through a helper. As in `agent/windows/service/files.cpp`: change them together. |
| `src/unpack.rs` | Whole folders. The format is `agent/windows/service/folder.hpp`'s. |
| `src/desk.rs` | The screen, through a helper. |
| `src/screen/wayland.rs` | The desktop: its screens, and what it says. |
| `src/screen/capture.rs` | Taking pictures while someone watches. |
| `src/screen/ffmpeg.rs`, `flv.rs` | Encoding them. |
| `src/screen/input.rs`, `inject.rs`, `keymap.rs` | The mouse and keyboard. |
| `src/screen/clipboard.rs` | The clipboard. |
| `src/screen/sound.rs` | What it plays. As in `agent/windows/capture/audio.cpp`: change them together. |
| `src/pictures.rs` | Pictures on it, to viewers and from them. As in `agent/windows/service/clipboard_images.cpp`: change them together. |
| `src/power.rs` | Locking, signing out, sleeping, restarting and shutting down, by logind. Only as the service: the tests' agents mustn't do it to your computer. |
| `src/metrics/` | How busy the computer is, and has been: `read.rs` from `/proc` and `/sys`, `mod.rs` the history. |
| `src/relay.rs` | Enrolling, and the connection. |

It lists what it has as its features: `shell`, `files`, `metrics`, `config`, and `screen`
and `audio` when there's a desktop to show. The relay offers viewers nothing else. Whether
its config lets anyone use them, it says as each viewer joins.

## Accounts

- **The service is root's**, so that a shell can't read the machine's key or
  change its config: `/var/lib/hawk-agent` and `/etc/hawk-agent`.
- **Who is signed in** is whoever has the session shown on `seat0`, from logind's
  files in `/run/systemd`. On a server that's nobody, ever.
- **An account by its name** is a person's: from `UID_MIN` in `/etc/login.defs` on,
  with a shell to sign in to. Never root, whatever it's called, nor a service's.
  What someone may use, their permissions say (`terminal.open@account:kim`), and
  it's looked up again each time.
- **Changing user is the last thing before a program starts** (`Account::enter`),
  with nothing of the service's environment left.
- **The desktop is only its user's.** So the service starts itself again as them
  (`hawk-agent desktop`), and the two talk over a pipe. That helper is started and
  ended as people sign in and out, and holds no keys.
- **So are their files** (`hawk-agent files`). Root writing into a folder that's
  somebody's would follow a link they put there. This helper starts when a viewer
  first asks for something, and ends when its user is gone or nobody asks for a
  while.
- **Run as an ordinary user**, everything is that user's, as in the tests.

## The screen

- **wlroots' protocols, not the portal.** The desktop portal asks whoever sits
  there each time, and Hyprland's can't take the mouse and keyboard at all. So
  this is for Hyprland, Sway and the like; GNOME and KDE need the portal.
- **A picture is taken when something changed** (`copy_with_damage`), at most
  60 times a second. A still screen is sent again 10 times a second.
- **`ffmpeg` is a program of its own.** The agent is static, for every
  distribution, so it can't load libraries. Pictures go to it without being
  copied (`sendfile` from the memory shared with the desktop), and come back as
  FLV, which says where each ends. Not with `-fflags nobuffer`: that loses the
  first picture, which on a still screen is the only one.
- **A keyframe or another bitrate is a new `ffmpeg`**, which takes about 60 ms.
- **Two keyboards**: one with the desktop's own layout for keys and shortcuts,
  one with a layout made of the characters typed, for text.

## The clipboard

- **Whoever copied something is asked for it at each paste**, and takes it along when
  they end. So the helper keeps what a viewer pasted until something else is copied,
  whether or not anyone still watches.
- **A paste is there before the next key is pressed**: the helper waits for the desktop.
- **Only while someone watches** is it read, and every copy told only if the config says
  `sync`.

## The sound

- **PulseAudio's own protocol**, over its socket, which PipeWire's `pipewire-pulse` speaks
  too: a static program can't load either's library. It's encoded here (libopus), as
  through `ffmpeg` it came 80 ms later.
- **Never a microphone.** What's recorded is an output's monitor, and the sound server is
  told never to move that to something else (`no_move`). Once the output goes away the
  recording ends, and the default one's begins.
- **Nothing is recorded** unless someone watches who may hear it, and silence isn't sent.
- **A packet that can't be sent at once is dropped**: the sound has a short queue of its
  own beside the pictures'.

Closing a shell hangs up on it, as closing a terminal window does. What was
started to outlive that (`nohup`, `tmux`) does, unlike on Windows.

## Build and test

From the repository's root:

```sh
cargo build --release -p hawk-agent
cargo build -p hawk-relay
HAWK_RELAY_BIN=target/debug/hawk-relay cargo test -p hawk-agent -- --include-ignored
```

The last tests go through a real relay: a shell, as your own user, and the
screen and sound of a desktop started for it (`tests/relay.rs` says how). They never
see or hear the one you're using.

`tests/service/run.sh` installs the service in a container with a systemd of its
own, and has somebody sign in at its screen. It needs `podman`.
