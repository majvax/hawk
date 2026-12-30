# Audit log

`audit_events` records who did what, on which machine, from which address
(see [Client addresses](004-security.md#client-addresses)) and browser. Account
events (sign-ins and failures, wrong codes, step-up, password and factor
changes, invites, people who asked to join, approved or refused (with the address, as the account is gone), accounts disabled, the relay's settings, an account's own limits, addresses the lists refused, an account's networks changed, sign-in alerts turned on or off, ways to be told about machines added or removed, browsers trusted or forgotten, relay groups made, changed and removed, people put in them and taken out), machine events
(enrolled, renamed, removed, shared, unshared) and view events (started
when the machine accepts, ended with its length and sealed shell/file
bytes each way, refused, elevated mid-view; the first shell, file and
picture-paste use per view; every power action, Ctrl+Alt+Del, process
ended (not which: it's sealed), config change and update install). The relay can't see content, so there is one
row per view per channel rather than per shell or transfer; quality
changes and plain input aren't recorded. No secret ever is: events are
built from typed fields only.

Recording never waits: events go through a bounded queue (4096) to one
writer task that inserts them in batches; when it's full, events are
dropped, counted and logged at warn. `GET /api/audit` (cursor-paginated,
newest first: `machine`, `user`, `kind` comma separated, `since`, `until`,
`before`, `limit` up to 200) shows a user what they did, what was done to
their account, and everything on the machines they own;
`GET /api/admin/audit` shows every account's to those with `activity.see`:
events about accounts and the relay. Machine, fleet and view events are only in
it with the setting `operators.actions` on and the permission `activity.actions`,
and say which machine only with `operators.machines` and `activity.machines`
(`relay/src/sight.rs`). `sees` in the answer says which. The terminal follows
the same settings.
