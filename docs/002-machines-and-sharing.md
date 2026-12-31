# Machines and sharing

Every machine has its own key pair and is in one fleet, whose owner is the machine's.
Everyone has a fleet of their own. The fleet's list of signed changes says which
machines are in it and who may do what there (see
[Fleets, groups and permissions](roadmap/024-fleets-and-permissions.md)).

- **Enrolling:** in the dashboard or the native app, **Add machine** makes a
  one-time enrollment code (25 characters, valid 1 hour) with the relay's
  address and pin, for hawk-setup's window or as one command,
  `hawk-setup install agent --relay <address> --pin <pin> --code <code>`
  (see [setup/](../setup/README.md)). The code is made on your device, and the relay
  only ever gets its hash: it keys the bindings that let the machine and its
  owner trust each other's keys (see
  [End-to-end encryption](003-encryption.md)). The
  service creates an ECDSA P-256 key in the machine's TPM (or the software
  key store without one) and sends the public key with the code's hash. The
  relay stores the public key, and consumes the code only once the machine
  has proven it holds the private key. The device that made the code then checks
  the machine's key with it and signs the machine into the fleet. Until then nobody
  can use it, the owner included.
- **Enrolling many:** a fleet can have an enrolment key, in a setup file. Each machine
  signs itself into the list with it, without a code (see
  [Adding many machines](roadmap/024-fleets-and-permissions.md#adding-many-machines)).
- **Connecting:** hello, then the relay sends a fresh 32-byte challenge and
  the machine signs it (`hawk-machine-auth-v1\0 || nonce`, verified with
  `ring`). An unknown or removed machine, a failed proof, a spent or expired
  code, or a disabled owner closes the socket with `1008` (policy violation)
  before the machine is registered. Nothing secret is stored server-side or
  sent over the wire. The dashboard shows owners whether each machine's key
  is in a TPM ("software key" otherwise); that's as reported by the
  machine, not attested.
- **Removing** a machine (owner only) is a change in the list too. The relay then
  deletes its public key and disconnects it, and its shares end. To bring it back,
  or move it to another account, enroll it again.
- Live connections are keyed by machine, so the dashboard also lists your
  machines while they're offline, with when they were last seen.

## Sharing

An owner can share a machine with another existing account (the admin
invites them first if they have none). A share is a set of permissions, one for each
thing there is to do (`client/src/may.rs`), with ready-made sets to choose from:
*Can watch*, *Can control*, *Terminal only*, *Health only*, *Full control* and
*Everything* (`dashboard/src/permissions.ts`, `app/lib/permissions.dart`). They only
fill the permissions in: the machine knows nothing of the sets.

The owner always has full access and sees, live, who is watching each of
their machines. Access is enforced twice. The relay reads the list, tells a
dashboard only about machines its user can access, and checks what it passes on. The
machine reads the same list and checks again: every share, and every one taken back,
is a change the owner's device signed, so not even the relay can add
a viewer. Changing a share, renaming or removing a
machine all apply to open dashboards immediately. Someone who loses a permission
mid-view loses what it was for: the stream, the keys held down, a shell or a script.

Sharing needs the recipient's identity key, so they must have logged in
once. The owner's device pins each recipient's key the first time it's
seen and shows its fingerprint; a different key later is refused until the
owner confirms it with them.

A share can also be temporary. These combine freely:

- **Expiry:** for 30 minutes up to a week, or until a chosen date and
  time. When it runs out the share is over and a live
  viewer is cut off, the same as when it's revoked. **+1 h** extends it.
- **Scheduled start:** the share grants nothing until its start time
  (e.g. tomorrow 9:00 for 2 hours), then appears on the viewer's dashboard
  live.
- **One visit:** the share is used up when the viewer stops watching, or
  leaves for more than 60 seconds (long enough for the dashboard to
  reconnect and resume after a network blip). A machine going offline mid-view
  doesn't use it up.

Sharing again with the same person replaces the share's terms. A timer in
the relay wakes at the next start or expiry, so changes land within about a
second. Starts and ends can be at most a year away.

## Input

A viewer with `screen.control` can use the machine as well as watch it: clicking the live screen hands it your mouse and keyboard,
and clicking away (or **Control** again) takes them back. **Full screen** also
asks the browser for a keyboard lock where it supports one (Chromium), so
shortcuts it would otherwise keep (`Alt+Tab`, `Ctrl+W`, `Esc`) go to the
machine too; holding `Esc` leaves full screen.

- The dashboard sends pointer positions as a fraction of the screen, button
  presses, wheel notches and physical keys (`KeyboardEvent.code`). Pointer
  moves are coalesced to one per repaint.
- Input is sealed for the machine, so the relay can't read it. The relay
  still checks the sender on **every** input message: input from
  someone without `screen.control`, or from a dashboard that isn't watching that machine at that
  moment, is dropped without an answer, and each dashboard is capped at 500
  events a second.
- The machine opens each event with that viewer's session key, refuses any
  it has already seen (so input can't be replayed), checks that they
  may, clamps positions and wheel deltas, and rejects unusable
  events.
- When a viewer stops watching, or their share changes mid-session (which
  restarts their view), the machine releases whatever that viewer's input
  was holding down, unless another viewer holds it too. The dashboard
  releases it as well when the screen loses focus, so nothing stays pressed
  on the machine with nobody pressing it.
- The machine replays events with `SendInput`, as physical scancodes and
  absolute desktop positions — see
  [Input Injection](007-windows-design.md#3-input-injection) for what that reaches and what it can't (`Ctrl+Alt+Del` and the
  UAC prompt, among others).
- Desktop Duplication doesn't put the machine's own mouse cursor in the
  captured frames, so while controlling, the viewer's own pointer stands in
  for it; someone only watching sees no pointer at all.
