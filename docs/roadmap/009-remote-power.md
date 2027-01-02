# Remote power actions, reboot-and-reconnect and Wake-on-LAN

*Status: built, except Wake-on-LAN.*

Built: lock, sign out, sleep, hibernate, restart and shut down from the live view's **Power
▾** menu, sealed end to end like input. The relay holds a machine that
announced a restart as *restarting* for up to ten minutes. hawk-capture
runs at the sign-in screen when nobody is signed in, and the service
relaunches it whenever the console moves to another session. Still to
come: Wake-on-LAN. The machine says in its hello whether it can sleep and
hibernate (a PC with Modern Standby can't be put to sleep), and ends its
connection before any sleep, so it's offline at once and connects anew when
it wakes. Lock is a disconnect of the
console session (`WTSDisconnectSession`), which the service can do
without going through the helper. On Linux, logind does
it (`agent/linux/src/power.rs`), only for the installed service. Where a program
blocks it and logind wants a password, as since systemd 257, systemd is asked
itself. The original plan:

The usual reason to still need someone physically at the machine is that it
needs a restart, or it's off.

* **Actions:** lock, sign out, sleep, hibernate, restart, shut down. The
  service is LocalSystem and can enable `SeShutdownPrivilege` for
  `InitiateShutdownW`; lock and sign-out are session operations, so they go
  through the helper (`LockWorkStation`) or `WTSLogoffSession`.
* **Restart and reconnect** is the one worth building properly. The
  dashboard marks the machine *expected back*, the relay holds the entry in
  a `rebooting` state with a deadline instead of showing it as simply
  offline, and the service — auto-start in Session 0 — reconnects before
  anyone signs in. The live view resumes by itself when capture is possible
  again.
* **What you come back to is the sign-in screen.** That's capturable:
  Winlogon's session exists before any user logs on and the helper can be
  launched into it as SYSTEM, exactly as it already is for the lock screen.
  Signing in remotely works even where the machine requires
  `Ctrl+Alt+Del` first: the live view's **Ctrl+Alt+Del** has the service
  call `SendSAS` (see
  [Input Injection](../007-windows-design.md#3-input-injection)), so the requirement stays on.
  (Originally: unless the machine requires it, which only Windows itself
  can generate; turning the requirement off was left to the operator.)
* **Confirmation and role.** Never offered to a **view** share; owner or
  **control** with an MFA step-up, an explicit confirm naming the machine,
  and a warning that unsaved work on the machine is the user's, not the
  viewer's, to lose.
* **Wake-on-LAN.** A machine that is off cannot be told anything, so the
  wake comes from a *peer*: another enrolled machine on the same broadcast
  domain sends the magic packet. The relay records each machine's NIC MAC
  addresses and last-seen local subnet at enrollment, picks a peer that
  matches, and asks it to send. Honest limits, stated in the UI rather than
  discovered: no peer on that subnet means no wake; the target's firmware
  and NIC driver must allow waking (*Allow this device to wake the
  computer*); and Windows **Fast Startup** makes a "shut down" machine
  unwakeable on many NICs, so the docs say to disable it or to use
  hibernate instead.
