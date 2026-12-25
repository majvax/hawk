# Agent

`hawk-agent` makes a Linux computer a Hawk machine with a terminal, and
nothing else yet. It runs as an ordinary user, and every shell is that
user's. How to install it is in `/docs/machine` in the dashboard
([dashboard/docs/03-machine.md](../dashboard/docs/03-machine.md)).

To the relay and the viewers it's what `machine/service` is on Windows: it
proves its own key, lets in only who the owner signed for, and seals what it
sends. `src/access.rs`, `src/hub.rs` and `src/shells.rs` mirror
`machine/service/e2e.cpp` and `shell.cpp`: change them together.

| File | |
|---|---|
| `src/unix.rs` | The commands. |
| `src/state.rs` | This machine's key and what it remembers, on disk. |
| `src/access.rs` | Who the owner's signatures let in. |
| `src/hub.rs` | The viewers here now, and the encryption with each. |
| `src/shells.rs`, `pty.rs`, `history.rs` | The shells. |
| `src/relay.rs` | Enrolling, and the connection. |

It says it speaks protocol 2, which had shells and none of what came after
for Windows, and lists `shell` as its only feature.

Closing a shell hangs up on it, as closing a terminal window does. What was
started to outlive that (`nohup`, `tmux`) does, unlike on Windows.

## Build and test

From the repository's root:

```sh
cargo build --release -p hawk-agent
cargo build -p hawk-relay
HAWK_RELAY_BIN=target/debug/hawk-relay cargo test -p hawk-agent -- --include-ignored
```

The last test opens a shell through a real relay, as your own user.
