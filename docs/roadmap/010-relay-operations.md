# Relay operations

*Status: built.*

Running the relay on a VPS should be a documented path, not an exercise.
It's one binary and one SQLite file, which makes this mostly packaging and
visibility.

Built: a distroless image (`Dockerfile`, `compose.yaml`) with
`hawk-relay healthcheck` as its HEALTHCHECK; `/healthz` and `/readyz`
(database answers, not stopping); `/metrics` behind a bearer token or on a
listener of its own, with fixed-set labels only; scheduled `VACUUM INTO`
backups with retention; and a graceful shutdown that drains requests,
closes sockets as going away and writes out the audit queue; JSON logs with
a request id on every line about one (`relay/src/logs.rs`); nginx and Caddy
examples; and commands to manage it (`hawk-relay manage`, `status`, `users`, `invite`
and so on) over a local socket; a guided install
(`installer/src/wizard.rs`); and certificates from Let's Encrypt over port
443 or through the domain's DNS (`relay/src/dns/`), with a key that stays
(`relay/src/acme.rs`). See
`dashboard/docs/02-relay.md`. The plan as it was:

* **Container image and compose file.** Multi-stage build (cargo release +
  `bun run build`) onto a slim base, running as a non-root user with a
  read-only root filesystem and volumes only for `data/` and `certs/`. The
  compose file sets the environment variables the relay's README already
  documents.
* **Health endpoints.** `/healthz` for liveness (the process answers) and
  `/readyz` for readiness (database openable, TLS material loaded, pin
  computed). Unauthenticated but deliberately contentless, so a load
  balancer can poll them without learning anything.
* **Metrics.** Prometheus `/metrics` on a *separate* bind address and port,
  so it isn't exposed with the dashboard: machines connected, dashboards
  and viewers, bytes and frames per second each way, **frames dropped per
  viewer** (the relay already drops a slow viewer to the next keyframe —
  that counter is how you see a bad link instead of guessing), auth
  failures, throttle and IP-list rejections, input event rates, database
  latency.
* **Structured logs.** A JSON log option carrying the resolved client
  address (from the [trusted-proxy work](001-ip-forwarding-and-lists.md)), a request id and the account
  id — and never a session token, cookie, invite token or enrollment code.
* **Backups and schema.** The SQLite database is the entire server state:
  accounts, shares, machine public keys. The docs should say how to take a
  consistent copy (`VACUUM INTO`) on a schedule and exactly what restoring
  an old one costs (sessions and invites die, machines enrolled since then
  have to re-enroll). Schema changes run as forward migrations at startup,
  and the relay refuses to start against a database newer than it knows
  rather than writing into it.
* **TLS renewal that keeps the pin.** Optional ACME built in, or a
  documented certbot path — in both cases reusing the key
  (`--reuse-key`), because machines pin the key, not the certificate. The
  rotation procedure in [Pinning](../005-tls-and-pinning.md#pinning) is the fallback when the key does change.
* **Reverse proxy recipe.** nginx and Caddy snippets with the WebSocket
  upgrade, buffering off, correct `X-Forwarded-For` / `X-Forwarded-Proto`,
  and the matching `HAWK_TRUSTED_PROXIES` hop count — a proxy configured
  without that pairing silently breaks the login throttle.
* A systemd unit for the non-container path, and a graceful shutdown that
  lets dashboards reconnect on their existing backoff rather than dropping
  them mid-frame.
