# Non-Windows hosts

**Started:** a Linux computer can be a machine with a terminal and file
transfer, and with its screen, mouse, keyboard, clipboard and sound on Hyprland, Sway and other wlroots desktops,
through [`hawk-agent`](../../agent/linux/README.md). A machine lists what it has in
its hello (`features`), and the relay and dashboard leave out the rest. Power
actions are there, too. It works as a Windows
machine does: the same config file, defaults, locked settings and share levels,
and a service that starts shells and shows the desktop as the signed-in user.
`hawk-setup` installs and updates it.
Still open: GNOME and KDE, through the portal, and macOS. What follows was written before
any of it.

The relay, the dashboard, the protocol, the account and sharing model and
the TPM-backed identity are all platform-neutral; everything
Windows-specific is on the capture side, and it is *deeply* specific — DXGI
Desktop Duplication, `SendInput`, Session 0, `CreateProcessAsUser`, the
secure desktop, `uiAccess`. A Linux host would use the
`xdg-desktop-portal` ScreenCast API over PipeWire for capture and `libei`
for input injection, with VA-API or NVENC for encoding; macOS would use
`ScreenCaptureKit` and `CGEvent`, and TPM identity becomes the Secure
Enclave. The service/helper split largely survives: a system daemon that
holds the relay connection and a per-session helper that captures and
injects is the same architecture, with systemd user sessions or
`launchd` in place of `WTSQueryUserToken`.

What doesn't survive is the headline feature. Capturing the login screen
and the authentication prompts is possible on Windows precisely because
SYSTEM is allowed onto the secure desktop; on Wayland the portal is built
to *prevent* exactly that without explicit interactive consent, and
`polkit` dialogs on the greeter are out of reach of a normal daemon. So a
Linux host would be a somewhat different product — fine for a desktop you
are signed into, unable to do unattended recovery — and that honesty, more
than the implementation effort, is what makes this a decision rather than a
task. A sensible first step is factoring the capture/encode/input
interfaces behind a platform-neutral boundary while the Windows
implementation is the only one, so the choice stays open.
