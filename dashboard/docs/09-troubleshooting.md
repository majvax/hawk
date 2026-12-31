# Troubleshooting

The two logs worth checking first:

- **The relay's output**, wherever you run it.
- **The machine's log**, `C:\ProgramData\HawkAgent\hawk-agent.log`.

## A machine never shows up, or stays offline

Look at the end of the machine's log.

- **Is the agent running?** `Get-Service HawkAgent` in PowerShell.
  Start it with `Start-Service HawkAgent`.
- **Is it pointed at your relay?** The log says `relay: connected to ...`
  or which address failed; `hawk-setup status` shows the address too.
  Change it with `hawk-setup install agent --relay <address>`.
- **`refusing ...: server key <pin> is not pinned`:** the relay's TLS key
  isn't the one the machine was given. Either the relay's key changed (a
  new certificate made without reusing the key), or a proxy in between
  presents its own. Set the right pin:
  `hawk-setup install agent --pin <pin from the relay's log>`. The
  machine retries every 30 seconds.
- **Certificate errors:** a machine without a pin checks the relay's
  certificate against Windows' trusted roots, which a self-signed one
  isn't in. Give the machine the relay's pin.
- **The relay is listening on 127.0.0.1:** other computers can't reach
  it. Set `HOST=0.0.0.0` (in development too), and
  allow the port in the firewall.
- **The relay has no TLS:** machines only connect over `wss://`. Give the
  relay a certificate.
- **Enrollment code expired or used:** codes last an hour and work once.
  Make a new one with **Add machine** and run the install command again.

## The machine shows "Not added"

It isn't in a fleet yet, so nobody can use it, you included. See
[Add it yourself](/docs/machine#4-add-it-yourself-if-needed).

## The screen stays black or never starts

- **Nobody is signed in at the PC.** An up-to-date machine shows the
  sign-in screen (see [signing in remotely](/docs/using#signing-in-remotely)).
  An older one needs someone to sign in at the PC, or an update.
- Check that `hawk-capture.exe` sits beside `hawk-agent.exe`, and look
  in the machine's log for why capture didn't start.

## "The machine refused this connection"

The machine checked your share and said no. The reason follows the
message. Usually the share or your time in a group ended, or what you did isn't ticked: ask whoever
looks after the machine. They can look it up with
[the table of people and machines](/docs/fleets#who-may-do-what).

If it says that you've been given access and it counts later, or has to be accepted, the machine
[waits before new access counts](/docs/machine-config#what-waits). Try again then, or ask
someone at the machine to accept it.

## A picture won't paste, or doesn't come over

- **"Too large"**: pictures go up to 8 MB as PNG and 8K pixels. Crop or
  scale it down, or send it as a file.
- **Only text comes over**: the clipboard held text as well, and text
  wins. Copy the picture on its own.
- **Nothing about pictures at all**: the machine's config has
  `images = false`, or the machine (or the relay) is older than pictures
  and handles text only.

## Clipboard, Files or Terminal is missing or says it's off

Either it isn't ticked for you (see
[Sharing](/docs/sharing#what-they-may-do)), or the machine's
[config file](/docs/machine-config) doesn't allow it. Remember to restart
the agent after editing the file by hand, and check the log for `config:`
lines if a change didn't take.

## A fleet's setting doesn't reach a machine

Look at what's written under it in the machine's **Settings**:

- **Only someone at the machine can turn it on**: it doesn't let terminals, files and the like be turned on from
  afar. Someone has to [allow that there](/docs/machine-config#letting-people-do-more-from-afar).
- **Only someone at the machine can change it**: the machine's file keeps it to itself.
- **Set by** another fleet: one nearer to the machine says something else.
- **Offline**: it follows once it's back.

## Ctrl+Alt+Del does nothing

The message over the screen says why. Usually it's Windows' policy on
who may press `Ctrl+Alt+Del` in software, which has to allow services:

- **Run `hawk-setup install agent` on the PC again.** It sets
  `SoftwareSASGeneration` under
  `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System` to 1
  (services), or to 3 where it was 2 (ease of access apps), and leaves it
  alone if it already allows services. Uninstalling puts it back as it
  was, unless it was changed since. A machine installed before this
  needs that once; updates don't change the policy.
- **Or set it yourself:** `gpedit.msc` > Computer Configuration >
  Administrative Templates > Windows Components > Windows Logon Options >
  **Disable or enable software Secure Attention Sequence**, enabled, set
  to **Services**.
- **On a domain**, a group policy can set it back. Ask whoever manages
  the domain's policies.

## "Take control" or "needs a fresh code"

You have two-factor on, and taking control, files and shells need a code
from the last 5 minutes. Press the button and enter the code from your
app.

## Sign-in problems

- **Lost your authenticator and recovery codes:** ask the admin to
  **Reset two-factor** for your account.
- **Too many attempts:** sign-in is limited after 10 failures in 15
  minutes. Wait, then try again.
- **"this account is disabled":** ask the admin.
- **Forgot your password:** it can't be reset, not even by the admin,
  because it's what unlocks your identity key. The way back is a new
  account from a new invite, with your machines enrolled again under it.

## The verification email never arrives

- Check spam.
- The relay's log shows `mail: sending failed` with the reason if the
  mail server refused it.
- `PUBLIC_URL` must be set for the link to point to the right address.
- **Send the link again** works once a minute, 5 times an hour.

## Browser warns about the certificate

When the relay gets its certificate from Let's Encrypt, `hawk-relay status`
says why there's none yet. See [Certificates](/docs/certificates#until-it-works).

The relay uses a self-signed certificate. Import `certs/dev-cert.pem` into
this computer's trusted roots, or give the relay a certificate from a real
CA.
