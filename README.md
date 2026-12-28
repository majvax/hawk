# Hawk

[<img src="dashboard/website/share.jpg" alt="A PC's screen travelling as blocks through Hawk's mark to a phone">](https://majvax.github.io/hawk/)

**[Website](https://majvax.github.io/hawk/)** · **[Docs](https://majvax.github.io/hawk/docs)**

A self-hosted, private remote desktop: control your own Windows PCs from any
browser, without exposing your home network or relying on a third party. The
PC and the browser both connect *out* to a relay you run, and what passes
through it is encrypted end to end.

1. **Relay**: a server you host. It handles accounts and pairing, and passes
   encrypted traffic between browsers and machines.
2. **Machine service**: starts at boot on each PC as a Windows service, and
   launches a capture helper in the interactive session while someone watches.
3. **Dashboard**: where you sign in, watch, control and share machines, in a
   browser or as a desktop app.

## Quick start

`hawk-setup` installs, updates and removes every part, from the project's
releases. Details: `/docs/machine`, `/docs/relay` and `/docs/updates` in the
dashboard, or in [dashboard/docs](dashboard/docs).

1. **Relay**, on a Linux server with systemd and a domain pointed at it. As root, with `hawk-setup-<version>-linux-x64` (or `-arm64`) from the [releases](../../releases):
   ```sh
   chmod +x hawk-setup-*-linux-x64
   ./hawk-setup-*-linux-x64 install relay
   ```
   It asks for the address, certificate, mail and updates (or takes them as options, for scripts), and ends by printing the relay's key pin and a one-time link to create the admin account.
2. **Admin account:** open that link, sign up, and set up two-factor login.
3. **Machine**, on the Windows PC to control. In the dashboard, *Machines → Add machine* shows the relay's address, its pin and a one-time code (valid one hour; keep the tab open until the machine appears). Run `hawk-setup-<version>-windows-x64.exe` as administrator and choose *Set up this PC*, or from an elevated terminal:
   ```powershell
   hawk-setup install machine --relay relay.example.com --pin <pin> --code <code>
   ```
4. **Desktop app** (optional; any browser does the same at the relay's address), then enter the relay's address. A relay installed by hawk-setup accepts the app out of the box.
   * **Windows:** `hawk-setup install app`, or `hawk-app-<version>-windows-x64-setup.exe` from the release.
   * **Arch Linux:** download the release's `PKGBUILD` into an empty folder, then `makepkg -si`. pacman updates it with the next release's `PKGBUILD`.
   * **Other Linux:** `hawk-app-<version>-linux-x64.AppImage`: `chmod +x` and run it. It updates itself. AppImages need FUSE 2 (`libfuse2`, or `fuse2` on Arch).

Releases aren't signed with a Windows code-signing certificate, so SmartScreen warns on the first run. What protects the install is hawk-setup's own check: everything it installs must match a manifest signed with the project's key (`minisign.pub`).

## Find your way around

| Folder | What it is | Language |
|---|---|---|
| [relay/](relay/README.md) | The server browsers and PCs connect to | Rust |
| [dashboard/](dashboard/README.md) | The web UI, the user docs, and the setup window's page | TypeScript, React |
| [machine/](machine/README.md) | What runs on the controlled PC: `hawk-service.exe`, `hawk-capture.exe` | C++ |
| [desktop-app/](desktop-app/README.md) | The dashboard in a native window | Rust, Tauri |
| [agent/](agent/README.md) | `hawk-agent`, the service on a Linux machine: its terminal, and the screen of some desktops | Rust |
| [client-core/](client-core/README.md) | The client side without a UI, for the native apps | Rust |
| [app/](app/README.md) | The native app, not released yet: Android, Windows and Linux | Dart (Flutter), Rust |
| [installer/](installer/README.md) | `hawk-setup`, both command line and window | Rust, Tauri |
| [updater/](updater/README.md) | The signed-update library | Rust |
| [scripts/](scripts/README.md) | Versioning, release tooling, running a build as the service | Python, PowerShell |
| [packaging/](packaging), [assets/](assets) | The Arch package; icons | |

The design is in [docs/](docs/README.md), one topic per file:

| | |
|---|---|
| [000-architecture.md](docs/000-architecture.md) | How the parts fit together |
| [001-authentication.md](docs/001-authentication.md) | Accounts, sign-in, two-factor, passkeys, email |
| [002-machines-and-sharing.md](docs/002-machines-and-sharing.md) | Enrolling machines, sharing them, input |
| [003-encryption.md](docs/003-encryption.md) | What the relay can't read, and how |
| [004-security.md](docs/004-security.md) | The other mitigations |
| [005-tls-and-pinning.md](docs/005-tls-and-pinning.md) | Certificates, and the key machines pin |
| [006-audit-log.md](docs/006-audit-log.md) | What the relay records |
| [007-windows-design.md](docs/007-windows-design.md) | Session 0, the secure desktop, input injection |
| [008-dashboard-hosting.md](docs/008-dashboard-hosting.md) | Served by the relay, or hosted elsewhere |
| [009-releasing.md](docs/009-releasing.md) | Versions, signing, publishing |
| [010-roadmap.md](docs/010-roadmap.md) | What's built, planned and being considered, with a page per feature |

To report a vulnerability, see [SECURITY.md](SECURITY.md). Changes are in
[CHANGELOG.md](CHANGELOG.md).

## Build from source

| Part | Toolchain | From the repository's root |
|---|---|---|
| Machine | MSYS2 UCRT64, or mingw-w64 on Linux | `cmake -S machine -B build -G Ninja -DCMAKE_BUILD_TYPE=Release && cmake --build build` (into `bin/`) |
| Relay, installer, desktop app | Rust (stable), one Cargo workspace | `cargo build --release -p hawk-relay` / `-p hawk-setup` / `-p hawk-app` |
| Dashboard | bun | `cd dashboard && bun install && bun run build` |

The desktop app and hawk-setup's window embed a build of the dashboard, so
that comes first: see their READMEs. To run a relay and dashboard for
development, see [relay/README.md](relay/README.md#development).

## License

Hawk is free software under the [GNU Affero General Public License v3.0](LICENSE) (`AGPL-3.0-only`). You can use, study, change and share it; if you distribute a modified version, or let others use a modified relay or dashboard over a network, you must offer them its source under the same license.
