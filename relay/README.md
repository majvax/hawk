# Relay

The server that browsers and machines connect to (Rust: axum + tokio, TLS via
rustls). Machines connect to `/v1/ws` and register with a `hello` message,
then stream H.264 frames up; dashboards connect to `/v1/dashboard` to see
who's connected and to start/stop watching a machine. It also serves the
[dashboard](../dashboard/README.md)'s build from `../dashboard/dist`.

Each viewer gets a bounded frame queue. A viewer that falls behind loses
frames until the next keyframe instead of making the relay buffer video for
it, and a new viewer starts on a keyframe.

How it works, by topic: [authentication](../docs/001-authentication.md),
[machines and sharing](../docs/002-machines-and-sharing.md),
[encryption](../docs/003-encryption.md),
[TLS and pinning](../docs/005-tls-and-pinning.md) and the
[audit log](../docs/006-audit-log.md).

## Development

Needs a Rust toolchain (`cargo`), and `bun` for the dashboard. From the
repository's root:

```sh
bash relay/scripts/generate-dev-cert.sh   # a local dev TLS cert in relay/certs/ (one-time)
cargo run -p hawk-relay                   # terminal 1: relay on :8080 (https/wss)

cd dashboard && bun install && bun run dev   # terminal 2: dashboard on :5173, proxies to :8080
```

A development relay keeps its state in this folder, ignored by git: `data/`
(the database and `secret.key`) and `certs/`.

```sh
cargo test -p hawk-relay
```

### Reaching it from another computer on the LAN

```sh
bash relay/scripts/generate-dev-cert.sh 192.168.1.150 my-pc   # add this PC's LAN address(es) to the cert
HOST=0.0.0.0 cargo run -p hawk-relay                          # instead of 127.0.0.1
```

(In PowerShell: `$env:HOST = "0.0.0.0"; cargo run -p hawk-relay`.) The script
reuses the existing key, so the pin enrolled machines check stays valid.
Windows Firewall also has to let port 8080 in; from an elevated PowerShell,
limited to the local subnet on Private networks:

```powershell
New-NetFirewallRule -DisplayName "Hawk relay (LAN)" -Direction Inbound -Protocol TCP -LocalPort 8080 `
  -Action Allow -Profile Private -RemoteAddress LocalSubnet
```

The other computer then browses to `https://192.168.1.150:8080`. The cert
is self-signed, so its browser warns until `relay/certs/dev-cert.pem` is
imported into that computer's trusted roots.

## Production build

```sh
cd dashboard && bun install && bun run build && cd ..   # builds dashboard/dist
cargo run --release -p hawk-relay                       # serves it, on :8080
```

Configuration is by environment variable: `HOST` (default `127.0.0.1`),
`PORT` (default `8080`), `HAWK_FRONTEND` (the pages to serve: `dashboard`,
`website`, both or `none`), `FRONTEND_DIST`, `WEBSITE_DIST`, `TLS_CERT_PATH`, `TLS_KEY_PATH`,
`HAWK_DB_PATH` (default `data/hawk.db`), `HAWK_SECRET_KEY_PATH` (default
`secret.key` beside the database), `PUBLIC_URL` (the address people reach
the dashboard at, used in links the relay logs and emails), `HAWK_SMTP_URL`
and `HAWK_MAIL_FROM` (see [Email](../docs/001-authentication.md#email)), `HAWK_ALLOWED_ORIGINS` (other
origins that may sign in with bearer tokens: any separately hosted
dashboard, comma separated), `HAWK_WEBAUTHN_RP_ID` and
`HAWK_WEBAUTHN_ORIGINS` (where passkeys work; see
[Passkeys](../docs/001-authentication.md#passkeys)),
`HAWK_TRUSTED_PROXIES` and `HAWK_PROXY_HOPS` (which reverse proxies are
believed about the client's address; see
[Client addresses](../docs/004-security.md#client-addresses)),
`HAWK_DENY_NETWORKS` and `HAWK_DASHBOARD_ALLOW_NETWORKS` (who may use the
relay, by address; accounts have lists of their own, which
`hawk-relay clear-networks <email>` clears; see [Address lists](../docs/004-security.md#address-lists)),
`HAWK_AUDIT_RETENTION_DAYS` (how many days the audit log keeps events,
default 90, `0` for forever; pruned hourly), `HAWK_RESULTS_MB` (what each
account's copies of scripts' results may come to, default 64, `0` for none), `HAWK_BACKUP_DIR`,
`HAWK_BACKUP_INTERVAL` and `HAWK_BACKUP_KEEP` (scheduled backups, below),
`HAWK_METRICS_TOKEN` and `HAWK_METRICS_ADDR` (metrics, below), and
`HAWK_SERVER_ROOT` (the directory the default paths are relative to;
defaults to this directory). `RUST_LOG` controls log verbosity and
`HAWK_LOG_FORMAT=json` makes each line a JSON object.
Networks, retention, results, private alerts and the backups' numbers are also
settings (`src/settings.rs`): the variable is what each is until somebody
changes it in the Admin tab or with `hawk-relay set`.
`/healthz` answers 204 while the relay and its database are up,
`/readyz` 200 (`{"status":"ok"}`) while it's also not stopping, and
`/api/version` gives the protocol version (not the release) to dashboards
before they sign in.

### Operations

| Variable | Default | |
|---|---|---|
| `HAWK_BACKUP_DIR` | unset: off | Scheduled backups of the database go here (`backup.rs`). |
| `HAWK_BACKUP_INTERVAL` | `24` | Hours between them. After a restart the next is due an interval after the newest there. |
| `HAWK_BACKUP_KEEP` | `7` | The newest this many are kept, older ones deleted. |
| `HAWK_METRICS_TOKEN` | unset | `/metrics` on the relay's port, for `Authorization: Bearer <token>` (16+ characters; compared as SHA-256 digests, in full). |
| `HAWK_METRICS_ADDR` | unset | `/metrics` on a plain-HTTP listener of its own instead (e.g. `127.0.0.1:9100`), and not on the relay's port; asks for the token too if one is set. |

- **Backups** are `VACUUM INTO` from a connection of their own on the
  blocking pool (a WAL read transaction: writers aren't held up), into
  `.hawk-<stamp>.db.tmp` created `0600` (its folder `0700` if the relay
  makes it), then `PRAGMA quick_check`, fsync, and a rename to
  `hawk-<stamp>.db`. They contain password hashes, sealed TOTP seeds and
  session hashes: treat them like the database. `secret.key` isn't in
  them.
- **Metrics** (`metrics.rs`) are written by hand in the text format, from
  process-wide atomics and the registry's counts at scrape time. Labels
  come from fixed sets only (role, route template, status class), so
  nothing identifying is exposed and the series stay bounded. Sign-in
  counters are taken from the audit events as they're recorded.
- **Certificates from Let's Encrypt** (`acme.rs`, `HAWK_ACME=on`): checked
  over TLS-ALPN-01 on the relay's own port, swapped in while it runs, always
  with the same key. The key, certificate and account are in `acme/` beside
  the database.
- **Certificates through DNS** (`dns/`, `HAWK_ACME_DNS`): for a relay the
  authority can't reach. OVH and Cloudflare are built in, and `script.rs` runs
  acme.sh's scripts or a program of the admin's. To build in another, add a
  file with `add` and `remove`, and an entry in `Settings`.
- **Commands** (`terminal.rs`, `hawk-relay --help`) ask the running relay
  over a Unix socket, `admin.sock` beside the database
  (`HAWK_ADMIN_SOCKET`, or `off`): one line of JSON each way. The socket is
  `0600`, and the relay asks the kernel for the peer's uid and answers only
  root and its own. The actions are the Admin tab's, from `admin.rs`, and
  are audited with `terminal: true` and no account. `manage`
  (`client/src/relay_pages`, ratatui) is a screen over the same requests, and
  `hawk relay` shows it over the API. `clear-networks` opens the database
  itself, so it also works with the relay stopped. Unix only.
- **Shutdown** on SIGTERM/SIGINT (Ctrl+C on Windows): listeners stop
  accepting and drain for up to 5 s, `/readyz` turns 503, every machine
  and dashboard socket is closed with 1001 (2 s for them to go, then
  they're dropped, ending their views in the audit log), and the audit
  writer gets 3 s to write what's queued (`AuditWriter::flush`). Exit 0.
- **Container:** `Dockerfile`, `.dockerignore` and `compose.yaml` at the
  repository's root (the Cargo workspace is the build context). The image
  is distroless and runs as uid 65532; `hawk-relay healthcheck` is its
  HEALTHCHECK, asking `/healthz` over TLS pinned to the relay's own
  certificate's key when there is one.

**Back up the secret key with the database.** The relay creates
`secret.key` (32 random bytes, readable by its owner only) on first start
and seals every TOTP seed under it, so a copy of the database alone doesn't
give the seeds away. Without the key, a restored database still works, but
every authenticator has to be removed by the admin and set up again.

### Dashboard connection

If the dashboard loses its link to the relay (relay restart, network loss)
it retries on its own: after 1s, then 2s, 4s, ... up to 30s, with jitter.
Coming back online retries straight away. Before each attempt it checks the
session is still valid, and returns to the login page if it isn't. An open
live view stays open and resumes once the link is back. If the machine is
offline at that point, it resumes when the machine reconnects.
