# Agent

What runs on a machine, so that its owner can reach it: `hawk-agent`, a service
that starts with the computer and keeps a connection to the relay. There are two,
one for each system:

| Folder | What it is | Language |
|---|---|---|
| [windows/](windows/README.md) | `hawk-agent.exe`, and `hawk-capture.exe` for the screen | C++ |
| [linux/](linux/README.md) | `hawk-agent` | Rust |

To the relay and the viewers they're the same thing. Both prove the machine's own
key, let in only who its owner signed for, check every request themselves, and seal
what they send. What a share may do, the config file and its defaults are the same
on both: change them together.
