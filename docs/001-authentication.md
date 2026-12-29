# Authentication

Accounts on the relay, signing in, and proving it's you. The relay's side is in
`relay/src/auth.rs`, `mfa.rs`, `trusted_devices.rs`, `totp.rs`, `passkeys.rs` and `mail.rs`.

## Accounts

Accounts are invite-only unless the relay's setting `joining.who` lets people
join (`relay/src/joining.rs`).

- **First run:** with no accounts in the database, the relay logs a one-time
  link (`.../invite/<token>`) that creates the first account and puts it in
  *Administrators*. Only
  someone who can read the server's output can claim it. Restarting before
  it's used replaces the link.
- **Inviting:** an operator with `accounts.invite` creates single-use invite links
  (valid 7 days) in the dashboard's Admin tab, and can revoke unused ones.
- **Joining:** `/api/signup` without a token works when `joining.who` is
  `approved` or `anyone`, and only once somebody runs the relay, so a stranger
  can't be its first account. `GET /api/joining` says which it is, for the
  sign-in page.
  - The account is a row in `users` from the start, with its identity key.
    `users.joining` is `ask` until an operator with `accounts.approve` answers,
    and `confirm` until the first sign-in or the opened link. There's no session
    before that: `login` checks the password, then says what's missing. An
    account that asks isn't listed among the users, can't be looked up to share
    with, or put in a group. Refusing deletes the row.
  - **Which addresses have an account isn't given away:** an address that's taken
    gets the same answer as a free one, and its owner a mail, at most one an hour.
    Where nothing has to be waited for that can't be hidden, and it's a 409.
  - **Brakes:** 5 an hour per address (a /64 for IPv6), 200 waiting at once, notes
    of 200 characters, one mail an hour to those who approve, which doesn't quote
    what a stranger typed. Accounts without an invite whose link ran out are
    deleted hourly while addresses have to be confirmed.
- **Relay groups** (`relay/src/relay_groups.rs`) say who runs the relay, and
  which part: an account may do what any of its groups allows, `*` being
  everything. They replace the single admin flag. Three rules are checked in
  one transaction with each change: nobody gives, changes or takes away more
  than they have; nobody acts on an account that may do more than theirs; and
  an account that isn't disabled is always left with everything. Every change
  asks for step-up and is in the activity log.
- **Disabling** an account ends the
  user's sessions, closes their open dashboards and disconnects the
  machines they own, immediately. No relay group grants access to
  other people's machines.
- **Settings:** every user's Settings tab, in the dashboard and the native
  app, picks the accent color (kept on that device), shows their identity key's fingerprint,
  changes their password (the current one is checked first; wrong guesses
  count toward the login throttle) and lists their sessions with the
  browser and IP each signed in from. A session can be revoked on its own,
  or all but the current one at once. Changing the password also ends every
  other session. Revoking closes that session's open dashboards immediately.
- **Sign-ins from somewhere new:** the relay keeps the networks (`/24`,
  `/48` for IPv6) and browsers (name and system) each account has signed in
  from, in `known_places`. A sign-in from a new one raises an alert in the
  account's other dashboards (`GET /api/account/sign-in-alerts`) and by
  email, unless the account turned them off, a step-up action. The session
  an alert is about can't see or answer it. "Not me" ends every other
  session and forgets the place. A later session from a place already
  alerted about does see the alert, so the email and the activity log are
  what someone with the password can't take back.
- Passwords never reach the relay. The browser stretches the password
  (PBKDF2-SHA256, 600,000 iterations, salted with the email) and derives
  two keys from it: an auth key, which is what login sends and what the
  relay hashes with argon2id, and a wrapping key, which encrypts the
  account's identity key before the relay stores it. At least 10 characters,
  checked by the dashboard. Accounts made before this send their password
  itself one last time on their next login, which upgrades them. Session
  and invite tokens are 32 random bytes; the database stores only their
  SHA-256.
- Sessions: `hawk_session` cookie, `HttpOnly`, `SameSite=Strict`, `Secure`
  under TLS (the relay's own, or a proxy's when `PUBLIC_URL` is https), valid 30 days. Every `/api/*` route except login, signup,
  invite lookup and email verification requires one, as does the
  `/v1/dashboard` socket, which also rejects a cross-origin `Origin`.
- Failed logins are throttled per client IP (10 per 15 minutes). Behind a
  reverse proxy, that's only the client's own IP once the proxy is in
  `HAWK_TRUSTED_PROXIES` (see [Client addresses](004-security.md#client-addresses)).

## Two-factor authentication

- **Authenticator apps (TOTP, RFC 6238):** SHA-1, 6 digits, 30-second
  steps, one step of clock drift either way. Settings shows a QR code and
  the key to type in by hand. A code from the app proves it was set up
  right before anything is stored. An account can have up to 8, and any of
  them signs in, so losing one phone isn't a lockout. Each factor remembers
  the last time step it accepted, so a code can't be used twice.
- **Passkeys (WebAuthn):** security keys, platform authenticators (Windows
  Hello, Touch ID, Android) and synced passkeys (`passkeys.rs`): a factor
  on top of the password, user verification preferred (and required from
  then on of a passkey that did it at registration), no attestation (only
  "none" or self-attestation is taken). The checks are the relay's own, in
  pure Rust: client data (type, challenge, origin, not cross-origin),
  authenticator data (RP ID hash, user present, backup flags, sign
  counter) and the signature, ES256, EdDSA or RS256, with `ring`; CBOR is
  read strictly (no trailing bytes, no indefinite lengths, small and
  shallow). They share the authenticators' table (`mfa_factors`, kind
  `passkey`: credential id, a JSON record with the COSE public key, its
  algorithm and flags, the sign counter in `last_counter`, transports),
  the limit of 8, the rules for adding and removing, and the
  admin's reset. Each challenge lives server side, in memory, for 2
  minutes, is spent by its first answer, and belongs to one account and to
  one session (adding one, stepping up) or one login ticket. A sign counter
  that goes backwards is refused and logged as a possibly copied key;
  synced passkeys, which count 0, aren't affected. No passwordless sign-in:
  a passkey answers where a code would.
- **Recovery codes:** the first factor (an authenticator or a passkey)
  comes with 10 single-use codes (80 random bits each), shown once. Only
  their SHA-256 is stored.
  Settings can replace the whole set. Signing in with one sends a notice.
- **Login** takes two steps for an account with a factor: the password
  gets a ticket (in memory, 5 minutes, 5 tries), and a code, or a passkey's
  answer to a challenge for that ticket (`POST /api/login/mfa/passkey`),
  trades it for the session. Wrong codes and refused passkey answers count
  against the client IP and against the account (10 per 15 minutes
  wherever they come from), and against the ticket's tries.
- **Trusted browsers:** the second step can also ask to trust the browser
  (`"remember": true`), which gets a `hawk_device` cookie: 32 random bytes,
  only their SHA-256 stored (`trusted_devices`), `HttpOnly`,
  `SameSite=Strict`, `Secure` under TLS, and only sent to `/api/login`. At
  the next login it stands in for the second factor of that account, after
  the password, and that session doesn't count as stepped up. It lasts 30
  days from when it was given, not from its last use; the admin can shorten
  that or turn it off (`security.trusted-browsers` in the relay's settings), for
  browsers already trusted too. Address and browser are kept to be looked
  at, never checked. At most 10 per account, the least recently used making
  room. Changing the password, adding or removing a factor, the admin's
  reset and disabling the account forget them all. A session remembers its
  browser (`sessions.device_id`): revoking the session forgets it, and
  signing out everywhere else forgets all the others.
  `GET`/`DELETE /api/account/devices` lists or forgets them. Never offered to
  a dashboard on another origin, which gets no cookies.
- **Step-up:** some actions need a factor proved in the last 5 minutes,
  checked by the relay on each request: enrolling, renaming, endorsing and
  removing a machine, sharing and unsharing, changing the password, adding
  and removing factors, new recovery codes, and every change in the Admin
  tab (reading it doesn't). A refused request answers 403 with
  `"stepUp": true`; the dashboard asks for a passkey (offered first, when
  the account has one this page can use) or a code (`POST
  /api/account/step-up`, after `/api/account/step-up/passkey` for a
  passkey's challenge) and tries again. Signing in with either counts as
  stepping up.
- **Control, files and shells** need the same over the dashboard socket.
  The relay can't read sealed messages, so it gates whole channels: a view
  is *elevated* when it starts inside the window, or later on `elevate`, and
  stays elevated until it ends. Until then the relay drops the view's
  input, file and shell messages (watching and the clipboard aren't
  affected), and the dashboard shows **Confirm to control**.
- **Adding or removing a factor** ends every other session. The first
  factor is confirmed with the password, later ones by stepping up, so a
  stolen session can't quietly add its own. A passkey is added in two
  steps: `POST /api/account/mfa/passkey/setup` (the password or the
  step-up is checked here) gives the challenge, and
  `POST /api/account/mfa/passkey` registers what the browser made.
- **Admin:** the Users table shows who has two-factor on. **Reset
  two-factor** removes every factor and recovery code of an account that
  lost them all, and signs it out. **Two-factor for every account** (only once the
  admin has it) confines every account without a factor to setting one up
  after signing in, and keeps anyone from removing their last one.
- **Audit:** `mfa_added` and `mfa_removed` say which kind of factor and
  its name; `step_up`, `sign_in` and `mfa_failed` say whether it was a
  passkey, a code or a recovery code, and `sign_in` whether a trusted
  browser stood in for it. `device_trusted` and `device_forgotten` say when
  one was added or removed.
- Security notices (a factor added or removed, new recovery codes, a
  recovery-code sign-in, a password change, a reset by the admin) go to the
  account's email address when a mailer is configured.

## Passkeys

A passkey is bound to a relying party ID (a domain), and browsers only let
pages on that domain or under it use it. The relay is told both:

- `HAWK_WEBAUTHN_RP_ID`: default, the host of `PUBLIC_URL` (or of the
  listen address). An IP address can't be one, so passkeys are off on a
  relay without a domain; `off` turns them off anyway.
- `HAWK_WEBAUTHN_ORIGINS`: the pages that may use them, comma separated.
  Default: the relay's own origin and every `HAWK_ALLOWED_ORIGINS` entry
  on the RP ID. Each has to be on the RP ID (or under it), and https, or
  http on `localhost`; the relay refuses to start otherwise.

A dashboard hosted elsewhere works when it shares a parent domain with the
relay: `dash.example.com` and `relay.example.com` with
`HAWK_WEBAUTHN_RP_ID=example.com`. One on an unrelated domain can only
have them if the RP ID is its domain instead (then the relay-served one
can't). The dashboard checks its own host against the RP ID and doesn't
offer passkeys where they can't work. That includes the desktop app,
whose page is at `tauri.localhost` (Windows) or `tauri://localhost`: no
relay's passkeys can be bound there, so the app only offers codes.
Changing the RP ID orphans every passkey made under the old one, and
turning passkeys off (or losing the domain) leaves them unusable: the
relay warns at start when passkeys are off with some registered, and an
account whose only factors are passkeys then needs a recovery code (or
the admin's reset). `HAWK_WEBAUTHN_RP_ID` must be a host name (letters,
digits, hyphens, dot-separated, at least one dot unless `localhost`; no
scheme, port, path or IP), or the relay refuses to start.

## Email

Optional. With `HAWK_SMTP_URL` (`smtps://user:password@host:465`, or
`smtp://user:password@host:587?tls=required` for STARTTLS) and
`HAWK_MAIL_FROM` (`Hawk <hawk@example.com>`), the relay sends:

- **Verification links.** A new account gets a link (valid 24 hours, only
  its hash stored) to confirm its address. It works in any browser, signed
  in or not. Until it's opened, the account can't sign in, unless it runs the
  relay or `joining.confirmed-email` is off; then no one can share a machine
  with it and it can't enroll one. Signing in, or the dashboard's banner, sends
  the link again, at most once a minute and 5 times an hour.
- **Security notices**, listed above. They never contain a link to act on.

With neither variable set there is no mailer: addresses are taken as
given, and nothing is sent. Accounts that existed before verification are
taken as confirmed. Mail goes out in the background, so a broken mail
server shows in the log, not in the dashboard.
