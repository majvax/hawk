# Trusted devices

*Status: built. See [Authentication](../001-authentication.md#two-factor-authentication).*

MFA at every single login is the thing that makes people choose the weakest
factor they can. So: after a successful MFA, the browser can be remembered.

* **A separate cookie for a separate job.** `hawk_device`, 32 random bytes
  with only the SHA-256 stored, bound to the account, `HttpOnly` /
  `SameSite=Strict` / `Secure` like the session cookie. It satisfies the
  *second factor* only — it is never a substitute for `hawk_session` and
  grants nothing on its own. Default 30 days, configurable, capped by admin
  policy.
* **It skips the login prompt, not step-up.** Opening a shell, removing a
  machine, granting a share or anything in the Admin tab still asks, on a
  trusted device as everywhere else. A remembered browser is a convenience
  at the door, not a key to the whole house.
* **No fingerprinting.** The device is the cookie. Tying it to IP or
  user-agent reads as extra security and isn't: a phone changes both
  several times a day, so it mostly produces lockouts, while an attacker
  who has the cookie usually has the user-agent too. The IP and browser are
  *recorded* for the owner to look at, not used as a check.
* **Listed and revocable** beside sessions, with browser, address, first
  seen and last used; revoke one or all. Changing the password, enrolling
  or removing a factor, or an admin disabling the account revokes every
  trusted device immediately — the same way those already end sessions.
* Capped per account (ten), and the admin can shorten the window or switch
  the feature off entirely for everyone. The window is fixed from the day a
  browser is trusted, so unused ones don't need to expire earlier.
* Only on the relay's own origin. A dashboard elsewhere (the desktop app)
  gets no cookies, and would have to keep the token where scripts can read
  it.
