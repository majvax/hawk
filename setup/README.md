# Setup

`hawk-setup` installs, updates and removes every part, from the project's
releases: the agent, the app on Windows and the relay on
Linux. On Windows it opens a window in the dashboard's style when
double-clicked; with a command it's a plain CLI that never opens one, for
scripts and servers. It's also the updater that the agent and the
relay's timer run.

How to use it: `/docs/machine`, `/docs/relay` and `/docs/updates` in the
dashboard (Markdown in [dashboard/docs](../dashboard/docs)).

## What it sets up

* **Agent (Windows):** `hawk-setup install agent --relay … --pin … --code …`, the same three values the dashboard shows under *Add machine*, or `--setup-file` with the file it saves there. The window offers a file it finds beside itself. Preflight in plain words before anything is written (administrator, Windows version, TPM, relay reachable with the pinned key), then `Program Files\Hawk\Agent`, the `HawkAgent` service (LocalSystem, auto-start, restart on failure), ProgramData locked to SYSTEM and administrators, an *Apps & features* entry, and enrollment followed live. Uninstall deletes the TPM key too.
* **Agent (Linux):** the same command and options. It fetches `hawk-agent`, which enrolls the computer and makes itself a systemd service (`hawk-agent install`), and leaves itself beside it in `/usr/local/bin`, for updates. An update has the new agent put itself in place (`hawk-agent place`), and the one before do the same again if the new one doesn't come up, so that each knows what it needs to run.
* **Relay (Linux):** `hawk-setup install relay` asks for what it needs on a full screen and checks each answer; `hawk-setup install relay --public-url https://… --tls letsencrypt|certbot|self-signed|existing|keep|proxy` asks nothing. With `--dns FILE`, Let's Encrypt checks the name in its DNS. A hardened systemd unit under its own `hawk` user, TLS whose key survives renewals (the relay's own, or certbot with `--reuse-key` and a deploy hook), firewall, and the pin and first admin invite printed at the end.
* **App:** on Windows `hawk-setup install app` or its own installer, for one person and without an administrator; from the window, which is an administrator's, it's for whoever is at the desktop. On Linux an AppImage, or the release's `PKGBUILD` on Arch.
* **Updates:** every part checks a signed release feed (see [updater/](../updater/README.md)). The agent runs `hawk-setup update agent` daily and the relay a systemd timer; each rolls back if the new version doesn't come up, the relay with its database. The app reads the same feed. The policy (`notify`, `auto`, `off`), channel (`stable`, `beta`), feed URL and key are set per install, and builds default to the feed of the repository they were built from, so a fork works with nothing to edit.

## Layout

| File | |
|---|---|
| `src/main.rs` | The commands. |
| `src/agent.rs`, `agent_config.rs` | The Windows agent: install, repair, uninstall, its `config.toml`. |
| `src/agent_linux.rs` | The Linux agent: install, update, uninstall. |
| `src/agent_status.rs` | What either agent last said it was doing. |
| `src/relay.rs` | The relay on Linux: systemd, TLS, firewall. |
| `src/proxy.rs` | A relay behind nginx or Caddy: which one is there, and the settings to give it. |
| `src/wizard.rs` | The questions `install relay` asks on a terminal, and the checks on the answers. |
| `client/src/relay_settings.rs` | The relay's settings and what a relay for oneself, the public or a company starts with. Shared with the relay. |
| `src/setup_file.rs` | The dashboard's setup file: the relay, pin and code. |
| `src/app.rs` | The app on Windows. |
| `src/gui.rs` | The window (Windows, `gui` feature). |
| `src/release.rs`, `archive.rs` | Getting a release and unpacking it; checking it is [updater/](../updater/README.md)'s job. |
| `src/probe.rs`, `report.rs` | Asking a relay for its key, and reporting progress. |

The window's page is in [dashboard/setup](../dashboard/setup) and
`dashboard/src/setup`, because it shares the dashboard's styles and
components.

## Build and test

From the repository's root:

```sh
cargo test -p hawk-setup
cargo build --release -p hawk-setup          # command line only
```

With the window, build its page first; it's embedded in the exe:

```sh
cd dashboard && bun install && bun run build:setup && cd ..
cargo build --release -p hawk-setup --features gui
```
