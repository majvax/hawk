# Safe IP forwarding, allow lists and deny lists

*Status: built (see [Client addresses](../004-security.md#client-addresses) and
[Address lists](../004-security.md#address-lists)), relay-wide and per account.
The relay-wide allow list doesn't cover machines. Per-machine lists were
dropped: a machine only knows a viewer's address from the relay, so they
wouldn't hold against a compromised one, which was their point.*

Two problems that have to be solved in this order, because the second is
worthless without the first.

**1. Trusting the forwarded address.** Failed logins are throttled per
client IP today, and the relay behind a reverse proxy sees only the proxy,
so every client shares one bucket. Reading `X-Forwarded-For` naively is
worse than not reading it: any client can send the header and pick its own
identity, defeating the throttle and any list built on it. The fix is an
explicit `HAWK_TRUSTED_PROXIES` (CIDRs) plus the number of hops the relay
actually sits behind — the client address is the *n*-th entry from the
right, and the header is ignored outright from a peer that isn't a trusted
proxy. No trusted proxies configured means the socket's peer address is the
only truth. The same resolved address is then what the throttle, the audit
log and the session list record.

**2. Lists.** Once the address is trustworthy, CIDR allow/deny lists (IPv4
and IPv6) at three scopes:

* **Relay-wide**, in config — a blanket deny for abusive networks, and
  optionally an allow list that turns the dashboard into a deny-by-default
  service reachable only from named networks.
* **Per account** — "my dashboard only logs in from home and the office."
* **Per machine** — "this machine accepts viewers only from these
  networks", set machine-side so a compromised relay account can't widen it
  (see the synced config file).

Evaluation is fail-closed and fixed in order: deny list wins over allow
list, a non-empty allow list implies deny for everything else, and a
request with no resolvable client address is denied when any list is
active. Lists apply to dashboard logins, to `/v1/dashboard` sockets and to
machine (`/v1/ws`) connections, with the rejection logged and visible in the
dashboard — a lockout that gives no feedback is a lockout you can't fix.
