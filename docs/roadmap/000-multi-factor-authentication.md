# Multi-factor authentication

*Status: TOTP, passkeys and recovery codes built.*

The relay is the only gate in front of every machine, so a stolen password
has to not be enough. TOTP, passkeys as a second factor, recovery codes,
step-up, the admin policy and reset are built (see
[Two-factor authentication](../001-authentication.md#two-factor-authentication)), as are email verification and security
notices. Passwordless sign-in and email codes are still to come. In rough
order of value:

* **TOTP** (RFC 6238, any authenticator app) — the baseline, works offline
  and needs nothing from the browser.
* **WebAuthn / passkeys** — hardware keys (YubiKey, Titan) and platform
  authenticators (Windows Hello, Touch ID, Android). Phishing-resistant
  because the credential is bound to the relay's origin, which a password
  or a TOTP code never is. Built as a second factor, accepted wherever a
  code is and offered first. Still to come: the passkey-only login that
  skips the password entirely, which needs discoverable credentials (the
  account's random WebAuthn user handle is already kept for it) and a
  thought-out answer for the identity key, which is unwrapped with the
  password today. Long-term that's the one worth making the default.
* **Recovery codes** — a short set of single-use codes shown once at
  enrollment, stored the way session and invite tokens already are (32
  random bytes, only the SHA-256 kept). Without these, a lost phone means
  an account only the admin can rescue.
* **Email codes** — last resort, and only where the relay has a working
  mailer. Weaker than the others (it moves the trust to the mailbox), so it
  should be opt-in rather than offered alongside the strong methods.

Design points:

* **More than one factor registered at a time.** A phone and a hardware key,
  with any of them satisfying the login, so losing one isn't a lockout.
* **Step-up, not just login.** Some actions deserve a fresh factor even in
  an already-authenticated session: enrolling or removing a machine,
  granting a share, taking control of a machine, opening a shell (see the
  **dev** role), and every Admin tab action. The check is on the relay, per
  request, with a short grace window — not a dashboard-side confirmation.
* **Admin policy.** The admin can require MFA for all accounts, or for
  accounts holding a `control`/`dev` share, and see who has it enrolled.
* **Enrolling MFA ends other sessions** and is itself a step-up action, so
  someone who has stolen a session cookie can't quietly add their own factor.
* Secrets at rest: TOTP seeds encrypted (not just hashed — they have to be
  recoverable to verify), WebAuthn credentials are public keys and need no
  protection beyond integrity. Verification is rate-limited per account as
  well as per IP, because the code space is small.
