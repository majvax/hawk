# Roadmap

- [x] Background SYSTEM service architecture & session monitoring
- [x] MinGW-w64 cross-compilation pipeline and CMake setup
- [x] DXGI Desktop Duplication screen capture loop
- [x] Keyboard/mouse input ingestion via `SendInput`
- [x] Self-hosted web relay server
- [x] Web browser client (Canvas/WebGL stream player + input listener)
- [x] Secure-desktop (UAC / lock screen) capture and control: hawk-capture runs as SYSTEM in-session and follows the input desktop
- [x] End-to-end encryption of video and input, with viewer access decided by the owner's signatures rather than the relay
- [ ] Self-signed certificate automation
- [x] Multi-factor authentication: TOTP, recovery codes, step-up, admin policy and reset
- [x] WebAuthn / passkeys as a second factor and for step-up (security keys, platform and synced passkeys)
- [ ] Passwordless sign-in with a passkey
- [x] Email ownership verification and security notices (when the relay has a mailer)
- [x] Trusted-proxy address resolution (`HAWK_TRUSTED_PROXIES`)
- [x] Relay-wide IP allow/deny lists (settings of the relay)
- [x] Per-account IP allow/deny lists, in Settings
- [x] Machine analytics (CPU/RAM/GPU/disk/network, processes) with charts, history kept on the machine, end-to-end encrypted
- [x] Analytics alerts (CPU, memory, disk, temperature, offline; checked in the browser or the native app), sparklines, temperatures, ending processes
- [x] `dev` role: a shell instead of a video stream, for low bandwidth (ConPTY as the logged-on user)
- [x] Choosing the shell, its account (the signed-in user, or SYSTEM for the owner) and 32 or 64-bit
- [x] Shells that outlive the connection, continued from any device of the same account
- [x] GUI and CLI installer (`hawk-setup`): machine, relay, app; preflight, repair, uninstall
- [x] Setup file from the dashboard with the relay URL, pin and enroll code, found by the installer beside itself
- [ ] Authenticode signing
- [x] Machine config file, schema-described and synced to the dashboard: control reads it, the owner edits it
- [x] Choosing among a machine's displays: per-display capture, display-aware input, hot-plug, `displays.shareable`
- [x] Rotated displays upright
- [x] All displays in one picture
- [x] Touch input: trackpad and direct modes, pinch-zoom of the picture on the viewer's side, the phone's keyboard and a row of extra keys
- [x] Text input as characters (`KEYEVENTF_UNICODE`), independent of the machine's keyboard layout
- [x] Audio (WASAPI loopback, Opus) alongside the video stream
- [x] Audio on the MSE fallback (Firefox for Android): Opus muxed into fragmented MP4
- [x] A/V sync: video slewed to the audio clock, a prefer latency / prefer sync toggle
- [x] Output device picker: listed for anyone watching, chosen by control for the stream
- [x] Quality presets, and Auto: adaptive bitrate steered by the relay from its own queues
- [ ] Quality: capture scale, keyframe interval, per-viewer layers (simulcast / SVC)
- [x] Clipboard sync (text): paste into the machine, pull from it, or sync, set by the machine's config file
- [x] Clipboard pictures: PNG both ways under the same modes, chunked so a large one never holds up input or video
- [x] File transfer into and out of one drop folder, resumable and hash-checked, off unless the machine's config turns it on
- [x] Remote power actions (lock, sign out, restart, shut down), reboot-and-reconnect, remote sign-in at the sign-in screen
- [x] Ctrl+Alt+Del from the live view (`SendSAS` from the service), including at a sign-in screen that asks for it
- [x] Sleep and hibernate, where the PC can
- [ ] Wake-on-LAN via a LAN peer
- [x] Relay operations: container image, health endpoints, metrics, scheduled backups, graceful shutdown
- [x] Structured JSON logs with request ids, reverse-proxy examples (nginx, Caddy)
- [ ] Relay operations follow-up: ACME built in
- [x] Trusted devices (remember a browser after MFA)
- [x] Separately hosted dashboard: bearer-token sessions, `HAWK_ALLOWED_ORIGINS` (CORS + socket `Origin` allow-list), relay address entered in the browser, protocol version in the handshake
- [x] Relay installer (Linux): `systemd` service, Let's Encrypt or self-signed TLS with a stable pinned key, frontend modes, first admin
- [x] Signed updates for every part from one release feed, with rollback; release CI on tags, signing offline
- [x] GitHub Pages: the website, its docs and the standalone dashboard, from any fork
- [x] A website (what Hawk is, and the docs), and the choice of pages when a relay is installed: dashboard, website, both or none
- [x] Native dashboard app (Tauri): standalone dashboard, signed updates
- [ ] Native dashboard app: full keyboard capture, identity key in the OS keychain
- [x] Session audit log: sign-ins, views, shells, files, power and config actions, shares, per account, machine and relay
- [ ] Audit log follow-ups: alerts (a sign-in from a new address), recordings kept on the machine
- [x] `/docs` in the dashboard: setup and usage guide, public, Markdown rendered at build time
- [ ] `/docs` follow-ups: prerendered HTML, search, generated reference tables, help links in context
- [ ] Third-party licence notices with every release

## Planned features

Design intent, one page each. A page for something already built says so at
the top, and keeps the original plan.

| | Feature | Status |
|---|---|---|
| 000 | [Multi-factor authentication](roadmap/000-multi-factor-authentication.md) | TOTP, passkeys and recovery codes built |
| 001 | [Safe IP forwarding, allow lists and deny lists](roadmap/001-ip-forwarding-and-lists.md) | built, without per-machine lists |
| 002 | [Machine analytics](roadmap/002-machine-analytics.md) | built: history on the machine, not the relay |
| 003 | [`dev` role: a shell, and nothing else](roadmap/003-dev-role.md) | built |
| 004 | [Installer](roadmap/004-installer.md) | built, except code signing |
| 005 | [Synced configuration file](roadmap/005-synced-configuration.md) | built |
| 006 | [Multiple displays](roadmap/006-multiple-displays.md) | built, except different screens for different viewers |
| 007 | [Audio](roadmap/007-audio.md) | built |
| 008 | [Clipboard sync and file transfer](roadmap/008-clipboard-and-files.md) | built |
| 009 | [Remote power actions, reboot-and-reconnect and Wake-on-LAN](roadmap/009-remote-power.md) | built, except Wake-on-LAN |
| 010 | [Relay operations](roadmap/010-relay-operations.md) | built |
| 011 | [Trusted devices](roadmap/011-trusted-devices.md) | built |
| 012 | [Native dashboard app](roadmap/012-native-app.md) | built, except full keyboard capture and keys in the OS keychain |
| 013 | [Documentation and about pages](roadmap/013-documentation-and-about.md) | first pass of `/docs` and the website built |
| 014 | [On-machine indicator](roadmap/014-on-machine-indicator.md) | not built |
| 022 | [Managing many machines](roadmap/022-managing-many-machines.md) | under way: overview, tags, alerts and inventory are built |
| 023 | [Scripts on many machines](roadmap/023-scripts-on-many-machines.md) | built |
| 024 | [Fleets, groups and permissions](roadmap/024-fleets-and-permissions.md) | under way: permissions, as whom, fleets, groups, settings for a fleet, waiting or accepting what's new, a second person, what setup recommends, the relay's own groups, its settings, what operators see, who can join, limits for each account, the starting points in setup, own permissions only, handing a fleet over, setting a relay up for a company and enrolment keys are built |

## Ideas under consideration

Not committed to. Each of these is a real feature with an open question
attached, which is why it isn't in the list above yet.

| | Feature | Status |
|---|---|---|
| 015 | [Session audit log](roadmap/015-session-audit-log.md) | events and sign-in alerts built; recordings open |
| 016 | [Attended access](roadmap/016-attended-access.md) | open |
| 017 | [WebRTC or WebTransport for the stream](roadmap/017-webrtc-or-webtransport.md) | open |
| 018 | [Quality controls](roadmap/018-quality-controls.md) | first part built |
| 019 | [Touch and mobile input](roadmap/019-touch-and-mobile-input.md) | built for the browser |
| 020 | [Non-Windows hosts](roadmap/020-non-windows-hosts.md) | started: a terminal, files, analytics and, on wlroots desktops, the screen on Linux |
| 021 | [ghostty-web for the terminal](roadmap/021-ghostty-web-terminal.md) | measured; xterm.js kept for now |
