# Running the relay

The relay is one Rust program. It serves this dashboard, the API, and the
WebSocket endpoints that browsers and machines connect to. Its state is
one SQLite database and one secret key file.

## Install on a server

On a Linux server with systemd (any current Debian, Ubuntu, Fedora…), as
root, with `hawk-setup-<version>-linux-x64` (or `-arm64`) from the
releases:

```sh
chmod +x hawk-setup-*-linux-x64
./hawk-setup-*-linux-x64 install relay
```

It asks [what the relay is for](#what-it-s-for), the address, the certificate,
[the web pages](#web-pages), mail, updates and the relay's settings, and checks each
answer against this server: whether the name leads here, the port is free,
the certificate and key belong together, the mail server answers. **Esc**
goes back to change an answer, and nothing is installed before the last
step.

In a script, give the answers as options instead. With `--public-url` it
asks nothing:

```sh
./hawk-setup-*-linux-x64 install relay --public-url https://relay.example.com --tls letsencrypt
```

Either way it checks the release's signature, then:

- installs the relay and its pages in `/opt/hawk`, running as its own
  `hawk` user under systemd (`hawk-relay.service`), locked down to its
  data folder, `/var/lib/hawk`;
- sets up [the certificate](/docs/certificates): with `--tls letsencrypt`
  the relay gets one and renews it by itself, over port 443 or, with
  `--dns`, through your domain's DNS; `--tls
  self-signed` makes one, `--tls proxy` leaves it to
  [nginx or Caddy](#behind-a-reverse-proxy), `--tls existing --cert … --key …` uses
  yours, and `--tls keep` leaves the one an earlier install set up. Without
  `--tls`, one that's there and for this address is kept, or else it makes a
  self-signed one;
- opens the port in ufw or firewalld if one is running;
- prints the relay's **key pin** and the link to create the admin account.

| Option | Meaning |
|---|---|
| `--public-url` | Where people and machines reach it. Its port is the one it listens on, unless `--port` says otherwise. |
| `--port` | Listen here instead, behind a port forward. With `--tls proxy`, 8080 unless you say. |
| `--origin` | Another origin allowed to use this relay: a separately hosted dashboard. Repeat for several. |
| `--frontend` | The pages to install: `dashboard`, `website`, `dashboard,website` or `none`. See [Web pages](#web-pages). |
| `--smtp-url`, `--mail-from` | Mail, see [Email](#email). |
| `--updates` | `notify` (default), `auto` or `off`. See [Updates](/docs/updates). |
| `--start` | What a new relay is [for](#what-it-s-for): `private` (default), `public`, `managed` or `custom`. |
| `--set` | One of its [settings](#settings), such as `--set limits.machines=25`. Repeat for several. |
| `--company`, `--sites` | The [company](#for-a-company) a new relay is for, and its sites: `--sites "Paris, Lyon"`. |
| `--first-admin` | Whom the first account is for, by email. Nobody else can have it. |

Settings end up in `/etc/hawk/relay.env`; change them there and
`systemctl restart hawk-relay`. Run `hawk-setup status` to see what's
installed, and `hawk-setup uninstall relay` to remove it (the database,
settings and TLS key stay unless you add `--delete-data`).

Install again to change the address, certificate or mail server: it starts
from the answers you gave, and keeps accounts, machines and the settings you
added to `relay.env` yourself. If the new certificate can't be had, the
relay that was running is started again as it was.

A self-signed certificate is fine for machines and for Hawk's app, which pin
its key, but browsers warn about it: give the relay a domain and a real
certificate if people will use one.

### What it's for

The first question fills in the relay's [settings](#settings), so nobody has to know them all:

| | Private | Public | Managed |
|---|---|---|---|
| For | You, and people you invite | Anyone who asks | A company's machines, looked after by a team |
| Who can join | Only who's invited | Anyone, once approved | Only who's invited |
| Two-factor | Up to each | Every account | Every account |
| Operators see machines, and what's done on them | No | No | [Yes](#what-operators-see) |
| Machines for each account | No limit | 10 | No limit |
| Machines open at once | No limit | 3 | No limit |
| Bandwidth for each account | No limit | 50 Mbit/s | No limit |
| Room for scripts' results | 64 MB | 16 MB | 256 MB |
| Alerts to the relay's own network | No | No | Yes |
| Activity kept | 90 days | 90 days | 365 days |
| Backups | Daily, 7 kept | Daily, 7 kept | Daily, 30 kept |

Before the install, setup shows what was filled in. Keep it, or go through every setting:

```text
  ✓ What it's for  managed
  ✓ Address        relay.example.com
  ▸ Settings
      Limits, 5 of 7
        Machines                                ◂ No limit ▸
        Machines open at once                   No limit
        Bandwidth                               No limit
        Room for scripts' results               256 MB
```

- **Custom** fills nothing in. Every setting has to be answered, with what the other three
  have shown below it. In a script, `--start custom` stops and lists those that are missing.
- **It's only a start.** The relay doesn't remember which one it was, and every setting can be
  changed at any time, under **Admin** or with `hawk-relay set`. **Undo** there goes back to
  what was chosen here.
- None of them lets the relay, or who runs it, [open a machine](/docs/accounts#who-runs-the-relay).
- A relay that's already there isn't asked again. With `--start` or `--set`, what its settings
  start as changes, and those somebody changed since stay.

```sh
./hawk-setup-*-linux-x64 install relay --public-url https://relay.example.com --tls letsencrypt \
  --start public --set limits.machines=25 --set keeping.activity=30
```

In a container, use [`HAWK_START` and `HAWK_SETTINGS`](#run-it-in-a-container).

### For a company

With **Managed** or **Custom**, setup then asks three more things. Each can stay empty:

```text
  ▸ Company
      Company            Example Ltd
      Sites              Paris, Lyon, New York
      First account for  kim@example.com
```

- **Company and sites** become a [fleet](/docs/fleets) with one inside for each site. The
  relay can't make it, since people sign what's in a fleet. So it waits for the first
  administrator: once they've signed in, **Make it** does all of it, on their device.
- **First account for** is their email address. The invite then works for that address only,
  and with a [mail server](#email) they get it by email. Left empty, the first account is
  for whoever opens the link shown at the end.

![The first administrator signed in: the relay is for Example Ltd, with a button that makes its fleet](images/company.png)

The fleet belongs to whoever makes it. If you only install the relay, you can
[hand it over](/docs/fleets#hand-a-fleet-over) later. If **Make it** stops halfway, press it
again: it goes on from there.

These only count while the relay has no account. In a script or a container:

```sh
./hawk-setup-*-linux-x64 install relay --public-url https://relay.example.com --tls letsencrypt \
  --start managed --company "Example Ltd" --sites "Paris, Lyon" --first-admin kim@example.com
```

## Web pages

The relay can serve two sets of pages, and you choose which are installed:

| `--frontend` | At the relay's address |
|---|---|
| `dashboard` (the default) | The dashboard, with these docs at `/docs`. |
| `website` | The website: what Hawk is, and these docs. Machines are used from the app, or a dashboard hosted elsewhere. |
| `dashboard,website` | The website at `/`, and the dashboard at `/dashboard`. |
| `none` | No pages, only what the apps and machines talk to. |

To change it later, run the install again, or in a container set
`HAWK_FRONTEND`. Updates keep your choice. Accounts, machines and what's
allowed stay the same either way: this only decides what a browser finds.

Without the dashboard, invite links are pasted in the Hawk app, and links in
emails open a small page of the relay's own.

### The project's own pages

The same website, docs and dashboard are on
[GitHub Pages](https://majvax.github.io/hawk/). That dashboard works with any
relay that allows it and has a certificate browsers trust: install yours with
`--origin https://majvax.github.io`. You then trust that host with the page
that sees your password and your screen. A fork publishes its own copy: in
its **Settings → Pages**, choose **GitHub Actions** as the source.

## Build from source

You need a Rust toolchain (`cargo`) and [bun](https://bun.sh). All commands
run from the repository's root.

```sh
cd dashboard && bun install && bun run build && cd ..   # into dashboard/dist
cargo run --release -p hawk-relay   # builds the relay and runs it on 127.0.0.1:8080
```

By default it listens on `127.0.0.1` only. Set `HOST=0.0.0.0` to accept
connections from other computers.

### For development

```sh
bash relay/scripts/generate-dev-cert.sh   # self-signed certificate for localhost, once
cargo run -p hawk-relay                   # terminal 1: the relay on :8080
cd dashboard && bun run dev               # terminal 2: the dashboard on :5173, with live reload
```

A relay run this way keeps its database, secret key and certificates in
`relay/data` and `relay/certs`.

To reach a development relay from another computer on your network, add
this PC's address to the certificate and listen on every interface:

```sh
bash relay/scripts/generate-dev-cert.sh 192.168.1.150 my-pc
HOST=0.0.0.0 cargo run -p hawk-relay   # PowerShell: $env:HOST = "0.0.0.0"; cargo run -p hawk-relay
```

Then let port 8080 through Windows Firewall, from an elevated PowerShell:

```powershell
New-NetFirewallRule -DisplayName "Hawk relay (LAN)" -Direction Inbound -Protocol TCP -LocalPort 8080 `
  -Action Allow -Profile Private -RemoteAddress LocalSubnet
```

The other computer browses to `https://192.168.1.150:8080`. It warns about
the certificate until `relay/certs/dev-cert.pem` is imported into its trusted
roots.

## Run it in a container

The repository's `Dockerfile` builds the dashboard and the relay into one
small image (distroless: no shell, no package manager), running as a
non-root user (uid 65532). From the repository's root:

```sh
docker build -t hawk-relay .
```

Or start from `compose.yaml` there: set `PUBLIC_URL`, and either
`HAWK_ACME: "on"` for [a certificate from Let's Encrypt](/docs/certificates)
or your own certificate and key in `./tls`. Then `docker compose up -d --build`. The
link to create the admin account is in `docker compose logs relay`.

| In the image | |
|---|---|
| Port | `8443` (`PORT`); map it to 443 on the host. |
| `/var/lib/hawk` | Volume: the database, `secret.key`, and the Let's Encrypt certificate and its key. |
| `/var/lib/hawk-backups` | Where compose points `HAWK_BACKUP_DIR`, on a volume of its own. |
| `/etc/hawk/tls/cert.pem`, `key.pem` | Mount them read-only. Without them, or `HAWK_ACME`, the relay serves plain HTTP, for a proxy in front that terminates TLS. |
| Commands | `docker compose exec relay hawk-relay status`, and [the others](#manage-it-from-the-terminal). |
| Health check | `hawk-relay healthcheck`, which asks the relay for `/healthz`. |

`HAWK_START` says [what the relay is for](#what-it-s-for), and `HAWK_SETTINGS` gives single
[settings](#settings), one on each line:

```yaml
environment:
  PUBLIC_URL: https://relay.example.com
  HAWK_START: public
  HAWK_SETTINGS: |
    limits.machines=25
    keeping.activity=30
```

They say what each setting starts as. One that somebody changes under **Admin** stays as they
made it. With `HAWK_START: custom`, a new relay doesn't start until `HAWK_SETTINGS` has every
setting; the log lists those that are missing.

Every [environment variable](#environment-variables) works as usual;
`HOST`, `PORT`, `FRONTEND_DIST`, `WEBSITE_DIST`, `HAWK_DB_PATH` and the TLS paths are set
to the paths above. Files you mount (the TLS key, a bind-mounted data
folder) must be readable, or writable for data, by uid 65532. The root
filesystem can be read-only (compose does that) with a tmpfs on `/tmp`.

## Environment variables

| Variable | Default | What it sets |
|---|---|---|
| `HOST` | `127.0.0.1` | Address to listen on. `0.0.0.0` for every IPv4 interface, `[::]` for IPv6 and IPv4 both (what hawk-setup sets). |
| `PORT` | `8080` | Port to listen on. |
| `PUBLIC_URL` | the listen address | The address people reach the dashboard at. Used in the links the relay logs and emails. Set it in production. |
| `TLS_CERT_PATH` | `certs/dev-cert.pem` | TLS certificate (PEM). |
| `TLS_KEY_PATH` | `certs/dev-key.pem` | TLS private key (PEM). |
| `HAWK_ACME`, `HAWK_ACME_EMAIL`, `HAWK_ACME_DNS`, `HAWK_ACME_DIRECTORY`, `HAWK_ACME_CA_FILE` | off | A certificate from Let's Encrypt, instead of those files. See [Certificates](/docs/certificates#built-in). |
| `HAWK_START` | `private` | What the relay is [for](#what-it-s-for): `private`, `public`, `managed` or `custom`. It fills in the [settings](#settings), until somebody changes them. |
| `HAWK_SETTINGS` | none | Single [settings](#settings), over what `HAWK_START` has: `limits.machines=25; keeping.activity=30`, or one on each line. `hawk-relay settings` lists their names. A variable of a setting's own counts over this. |
| `HAWK_COMPANY`, `HAWK_SITES` | none | The [company](#for-a-company) the relay is for, and its sites with commas between them. Only until there's an account. |
| `HAWK_FIRST_ADMIN` | none | The email address of whom the first account is for. Nobody else can use its invite. |
| `HAWK_DB_PATH` | `data/hawk.db` | The SQLite database. |
| `HAWK_SECRET_KEY_PATH` | `secret.key` beside the database | The key two-factor secrets are encrypted with. |
| `HAWK_SMTP_URL` | none | Mail server, to send verification links and security notices. See [Email](#email). |
| `HAWK_MAIL_FROM` | none | Sender address, e.g. `Hawk <hawk@example.com>`. |
| `HAWK_SMS_URL`, `HAWK_SMS_FROM`, `HAWK_SMS_PER_DAY` | none | A service that sends alerts as text messages. See [Text messages](#text-messages). |
| `HAWK_ALERTS_PRIVATE` | off | `1` lets [alerts](/docs/analytics#alerts) call addresses in the relay's own network, and over plain `http`: a home automation server, your own ntfy. Every account can then make the relay call them, so leave it off if you don't trust them all. A [setting](#settings). |
| `HAWK_RESULTS_MB` | `64` | How much room each account has for copies of [scripts' results](/docs/using#when-a-machine-is-off), in megabytes. The oldest make way. `0` keeps none. A [setting](#settings). |
| `HAWK_FRONTEND` | `dashboard` | The pages to serve: `dashboard`, `website`, both with a comma, or `none`. See [Web pages](#web-pages). |
| `FRONTEND_DIST` | `../dashboard/dist` | The built dashboard. |
| `WEBSITE_DIST` | `../dashboard/dist-website` | The built website. |
| `HAWK_ALLOWED_ORIGINS` | none | Other origins that may sign in to this relay, comma separated: any separately hosted dashboard. They get bearer tokens instead of the cookie. Hawk's app needs nothing here. |
| `HAWK_TRUSTED_PROXIES` | none | Reverse proxies in front of the relay, as addresses or networks (`127.0.0.1, 10.0.0.0/24`), comma separated. See [Behind a reverse proxy](#behind-a-reverse-proxy). |
| `HAWK_PROXY_HOPS` | `1` | How many of those proxies a request goes through, one after the other. |
| `HAWK_DENY_NETWORKS` | none | Addresses or networks (IPv4 or IPv6) that can't use the relay at all, comma separated. See [Limit who can connect](#limit-who-can-connect). A [setting](#settings). |
| `HAWK_DASHBOARD_ALLOW_NETWORKS` | none | When set, only these addresses or networks can reach the dashboard. Machines still connect from anywhere. A [setting](#settings). |
| `HAWK_WEBAUTHN_RP_ID` | the host of `PUBLIC_URL` | The domain passkeys are bound to; `off` turns them off. See [Passkeys](#passkeys). |
| `HAWK_WEBAUTHN_ORIGINS` | `PUBLIC_URL`, and the `HAWK_ALLOWED_ORIGINS` on the RP ID | The pages that may use passkeys, comma separated. |
| `HAWK_AUDIT_RETENTION_DAYS` | `90` | How many days the activity log keeps events. `0` keeps them forever. Older ones are deleted hourly. A [setting](#settings). |
| `HAWK_BACKUP_DIR` | none (off) | Where to write scheduled backups of the database. See [Backups](#backups). |
| `HAWK_BACKUP_INTERVAL` | `24` | Hours between backups. A [setting](#settings). |
| `HAWK_BACKUP_KEEP` | `7` | How many backups to keep; older ones are deleted. A [setting](#settings). |
| `HAWK_ADMIN_SOCKET` | `admin.sock` beside the database | The file the [terminal commands](#manage-it-from-the-terminal) reach the relay through; `off` for none. |
| `HAWK_METRICS_TOKEN` | none | Turns on `/metrics` for requests with `Authorization: Bearer <token>`. At least 16 characters. See [Metrics](#metrics). |
| `HAWK_METRICS_ADDR` | none | Serves `/metrics` on a listener of its own instead, e.g. `127.0.0.1:9100`, plain HTTP. With a token as well, it asks for it there. |
| `HAWK_SERVER_ROOT` | the repository's `relay` folder | The directory the default paths above are relative to. |
| `RUST_LOG` | `info` | Log detail, e.g. `debug`. |
| `HAWK_LOG_FORMAT` | `text` | `json` for one JSON object per line. See [Logs](#logs). |

## Settings

What can change while the relay runs is under **Admin** in the dashboard and the native app,
and a change counts at once, with no restart:

![The Admin tab's Security section: two-factor for every account, trusted browsers, addresses kept out, and which may open the dashboard](images/relay-settings.png)

| Part | Settings |
|---|---|
| **Joining** | [Who can have an account](/docs/accounts#letting-people-join): only who's invited, anyone once approved, or anyone; and whether an [email has to be confirmed](/docs/accounts#email-confirmation) first |
| **Security** | [Two-factor for every account](/docs/accounts#requiring-it-for-everyone), how long a browser is trusted, and [which addresses may connect](#limit-who-can-connect) |
| **New machines** | [What setup recommends](#recommend-settings-for-new-machines) |
| **What operators see** | [Names of machines and which are online, and what's done on them](#what-operators-see) |
| **Limits** | [What each account can take up](#limits-for-each-account): machines, how many are open at once, bandwidth, room for scripts' results |
| **Alerts** | Whether they may go to addresses in the relay's own network |
| **Keeping** | How long activity is kept, how often there's a [backup](#backups), and how many are kept |

- Each part takes a permission of its own: see [Who runs the relay](/docs/accounts#who-runs-the-relay).
- **What each one starts as** comes from [what the relay is for](#what-it-s-for), `HAWK_SETTINGS`
  and the variables above marked as settings. Once somebody changes
  one here, that counts instead, whatever the variable says. **Undo** goes back to it.
- Keeping less deletes what's over it, so that's asked twice.
- Every change is in the activity log.

[In the terminal](#manage-it-from-the-terminal), as root on the relay's computer:

```sh
sudo /opt/hawk/hawk-relay settings
sudo /opt/hawk/hawk-relay set keeping.activity 365
sudo /opt/hawk/hawk-relay unset keeping.activity
```

What the relay needs to start stays in its variables: address, port, certificate, folders,
proxies and mail server.

### What operators see

Those who [run the relay](/docs/accounts#who-runs-the-relay) look after accounts, and don't
need to know what people do with their machines. So the Admin tab doesn't show it, until one
of two settings is turned on:

| Setting | What it shows |
|---|---|
| **Names of machines, and which are online** | A **Machines** section, with whose each one is, when it was last seen and its version |
| **What's done on machines** | Views, terminals, files, shares and changes to fleets in **Admin → Activity**: who, when and from where. Never what was in them |

![The setting, both parts on, and the Machines section it shows](images/what-operators-see.png)

- Turn them on where the machines are the company's, say. On a relay you run for friends,
  leave them off.
- With the names off, activity on machines is shown without saying on which.
- They take a permission too: a group sees no more than it's
  [ticked for](/docs/accounts#who-runs-the-relay), even with both on.
- [`hawk-relay`](#manage-it-from-the-terminal) goes by them as well: its `machines` and
  `activity` say when something is left out. How many machines there are is always shown.
- Turning one on or off is in the activity log, like any setting.
- **People are told.** Whoever makes an account, or adds a machine, reads what those who run
  this relay see. Those already here aren't told when it changes, so tell them yourself.

![Asking for an account on a relay that shows both: what those who run it see, above the button](images/told-what-operators-see.png)

**It's a courtesy, not a lock.** Whoever has the server can read its database, and find out
who connects to which machine and when. What nobody can read there, whatever the settings, is
what's on a screen, in a file or typed.

### Limits for each account

| Setting | What it limits |
|---|---|
| **Machines** | How many are in the [fleets](/docs/fleets) an account owns, whoever adds them |
| **Machines open at once** | By one account, in all its tabs and apps together. Showing a machine's numbers alone, as the analytics page does, doesn't count |
| **Bandwidth** | What an account sends and gets through the relay, in Mbit/s: all its views, sound and files together |
| **Room for scripts' results** | How many [copies](/docs/using#when-a-machine-is-off) are kept. The oldest make way, and `0` keeps none |

The first three start with no limit, except on a [public](#what-it-s-for) relay. `0` means no
limit too.

- **Views and bandwidth count for whoever watches**, not for the machine's owner. Nobody uses
  up somebody else's.
- **Bandwidth works like a slower connection.** On *Auto*, the picture settles to it. With a
  quality chosen by hand, it gets less smooth. Downloads take longer. Under about 3 Mbit/s a
  screen is hard to work on.
- **A lower limit takes nothing away.** Machines stay, and so do open views. Nothing is added
  until there's room.
- Whoever reaches one is told which it is.

**One account can have its own.** Click **Limits** beside it under **Admin → Users**, or use
the terminal. **Same as everyone** takes them away again. It takes
[a permission](/docs/accounts#who-runs-the-relay), and each change is in the activity log.

![An account's own limits, open under it in the Users section](images/account-limits.png)

```sh
sudo /opt/hawk/hawk-relay limits kim@example.com
sudo /opt/hawk/hawk-relay limit kim@example.com limits.views 5
sudo /opt/hawk/hawk-relay limit kim@example.com limits.views relay   # as everyone's again
```

## TLS and the pin

The relay serves HTTPS whenever it finds a certificate and key. Without
one it falls back to plain HTTP with a warning. That's fine for a quick
local test, but machines always connect with `wss://`, so **a machine
can't connect to a relay without TLS**.

- **On the internet:** use a certificate from a real CA for a domain
  pointed at the server. The relay can get one from Let's Encrypt by
  itself. See [Certificates](/docs/certificates) for every way.
- **On a LAN:** `relay/scripts/generate-dev-cert.sh` (or `hawk-setup install relay --tls
  self-signed`) makes a self-signed one. Machines given its pin accept
  it as it is. Browsers have to trust it: import its certificate into
  *Trusted Root Certification Authorities*.

At startup the relay logs `relay certificate pin`, the SHA-256 of its TLS
**key**. The dashboard shows it with every enrollment code.
A machine with a pin refuses any other key, even one with a certificate
its system trusts, so a rogue CA or an intercepting proxy can't pose as
your relay.

Because the pin is the key, not the certificate, **renewing is fine as
long as the key stays the same**. The relay keeps it when it renews its
own certificate (with certbot: `--reuse-key`).
`generate-dev-cert.sh` also reuses the existing key. To move to a new key:

1. Add the new pin on every machine first, alongside the old one:
   `hawk-setup install agent --pin <old> --pin <new>`.
2. Then switch the relay to the new key.

## Passkeys

Passkeys (security keys, Windows Hello, Touch ID, a phone) work as a
second factor beside authenticator apps. A browser binds each passkey to a
domain, the **RP ID**, and only lets pages on that domain or under it use
it. That's what makes them phishing-proof, and why the relay has to know
where the dashboard is served. At startup it logs `passkeys are on` with
the RP ID and the origins it accepts, or why they're off.

- **The dashboard served by the relay** (the usual case): nothing to set.
  The RP ID is the host of `PUBLIC_URL`, e.g. `relay.example.com`.
- **A dashboard hosted on another subdomain**, e.g. `dash.example.com` with
  the relay at `relay.example.com`: set `HAWK_WEBAUTHN_RP_ID=example.com`.
  The dashboard's origin, already in `HAWK_ALLOWED_ORIGINS`, is picked up;
  or list every origin in `HAWK_WEBAUTHN_ORIGINS`
  (`https://relay.example.com,https://dash.example.com`).
- **A dashboard on an unrelated domain** (e.g. `you.github.io`): one RP ID
  can't cover both it and the relay's domain. Pick the one people use:
  `HAWK_WEBAUTHN_RP_ID=you.github.io` and
  `HAWK_WEBAUTHN_ORIGINS=https://you.github.io`. The other dashboard then
  doesn't offer passkeys; codes still work there.
- **An IP address only** (no `PUBLIC_URL` with a domain): passkeys are off.
  Browsers don't allow them on an IP.
- **Hawk's app** doesn't offer passkeys yet. People who use it need an
  authenticator app or recovery codes too.
- **Development:** with the dashboard's dev server,
  `HAWK_WEBAUTHN_RP_ID=localhost HAWK_WEBAUTHN_ORIGINS=http://localhost:5173`.

**Choose the RP ID before anyone adds a passkey.** Passkeys stay bound to
the RP ID they were made for: after a change, they stop working and have
to be removed (after signing in with a code) and added again.

Mistakes stop the relay at startup rather than in a browser: an origin
outside the RP ID, an IP or a URL as the RP ID, or plain `http` anywhere
but `localhost`.

## Email

Optional. With a mail server set, the relay asks new accounts to confirm
their address, tells account holders when their sign-in settings change,
and can send them their machines' [alerts](/docs/analytics#alerts).

```sh
HAWK_SMTP_URL='smtps://user:password@mail.example.com:465'
# or, for STARTTLS on port 587:
HAWK_SMTP_URL='smtp://user:password@mail.example.com:587?tls=required'
HAWK_MAIL_FROM='Hawk <hawk@example.com>'
```

Set both or neither: with only one, the relay refuses to start. Set
`PUBLIC_URL` too, so links point at the right address. With neither set,
nothing is sent and email addresses are taken as given.

### With Resend

If you have a domain, a service such as [Resend](https://resend.com) can send the mail from an
address on it. Its free plan is enough for a small relay.

1. In Resend, add a domain under **Domains**. A subdomain such as `hawk.example.com` leaves the
   mail of the domain itself alone.
2. Add the DNS records it shows where your domain's DNS is, and wait until it says *Verified*.
3. Make a key under **API Keys**, with *Sending access* only and only for that domain.
4. Give the relay the key. The user name is always `resend`:

```sh
HAWK_SMTP_URL='smtps://resend:re_yourkey@smtp.resend.com:465'
HAWK_MAIL_FROM='Hawk <hawk@hawk.example.com>'
```

Whoever gets the key can send mail as that domain, but not read any. Other services that take
SMTP work the same way, with their own server, user name and password.

### With Gmail

Without a domain, a personal Gmail account can send the relay's mail:

1. Turn on [2-Step Verification](https://myaccount.google.com/security) for the Google
   account, if it isn't.
2. Make an [app password](https://myaccount.google.com/apppasswords) for Hawk. Google shows
   16 letters, once.
3. Give the relay both, with `%40` for the address's `@` and the letters without spaces:

```sh
HAWK_SMTP_URL='smtps://you%40gmail.com:abcdefghijklmnop@smtp.gmail.com:465'
HAWK_MAIL_FROM='Hawk <you@gmail.com>'
```

Mail comes from that address, whatever `HAWK_MAIL_FROM` says, so an account made for this is
better than your own. Google also limits how many mails go out in a day, which is plenty for
a small relay. The app password opens the whole mailbox: keep the file it's in readable by
root only, and remove the password in your Google account if it gets out.

### When mail doesn't arrive

Mail is sent in the background. If it doesn't arrive, look for
`mail: sending failed` in the relay's log.

## Text messages

Optional. With an account at [Twilio](https://www.twilio.com), or a service
that takes the same request, people can get their machines'
[alerts](/docs/analytics#alerts) as text messages. You pay for each one.

```sh
HAWK_SMS_URL='https://ACCOUNT_SID:AUTH_TOKEN@api.twilio.com/2010-04-01/Accounts/ACCOUNT_SID/Messages.json'
HAWK_SMS_FROM='+15550001111'
# What the whole relay may send in a day; 100 unless you say otherwise.
HAWK_SMS_PER_DAY=100
```

The relay posts a form to that address with `To`, `From` and `Body`, and the
user and password in it as basic authentication. With hawk-setup, add these to
the relay's `relay.env`; updates keep them.

A number is only used once its code has been typed in, so nobody can have the
relay write to someone else more than that once. One account can cause 5 codes
and 20 alerts a day. At Twilio, also allow only the countries you need, under
the geographic permissions of messaging.

If a message doesn't arrive, look for `text message service` in the relay's
log: it has the service's error code.

## Manage it from the terminal

On the relay's own computer, as root:

```sh
sudo /opt/hawk/hawk-relay status
```

In Docker: `docker compose exec relay hawk-relay status`.

From your own computer, [`hawk relay`](/docs/hawk#the-relay) has the same pages and commands, for an
account that may.

**`hawk-relay manage`** puts all of it on one screen that keeps itself up to
date: an overview, the users, the machines, what happened lately, the groups, the settings, and those who ask to join with the open invites. The keys are
at the bottom: invite someone, approve someone, disable an account, reset someone's
two-factor, put someone in a group, change an account's limits, back up, update. It asks before it changes anything.

| Command | What it does |
|---|---|
| `manage` | The screen. |
| `status` | Version, address, certificate and when it expires, pin, connections, backups. |
| `users` | The accounts: how many machines, two-factor, disabled or not. |
| `groups` | The [groups that run the relay](/docs/accounts#who-runs-the-relay), who is in them and what they may do. |
| `add-to-group <email> <group>`, `take-out <email> <group>` | Puts someone in one of them, or takes them out. `add-to-group sam@example.com Administrators` lets someone do everything. |
| `settings` | What the relay is [set to](#settings), with the name of each setting. |
| `set <setting> <value>`, `unset <setting>` | Changes one, or puts it back to what it was before anybody did. Lists go in quotes: `set security.denied-networks "203.0.113.0/24, 198.51.100.7"`. |
| `machines` | Every machine, whose it is, whether it's online and its release, if the settings [show them](#what-operators-see). |
| `activity` | The last 100 things that happened, as far as the settings [show them](#what-operators-see). The dashboard's **Admin → Activity** has the rest. |
| `invite` | Makes an invite link, for one new account. |
| `invites`, `revoke <invite>` | The links nobody has used yet, and stopping one by its number. |
| `asking` | Those who [asked for an account](/docs/accounts#letting-people-join) and wait for an answer. |
| `approve <email>`, `refuse <email>` | Lets one of them in, or not, which deletes what they entered. |
| `disable <email>`, `enable <email>` | Signs someone out and keeps them out, or lets them back in. Not the last one who may do everything. |
| `limits <email>` | What an account [can take up](#limits-for-each-account). |
| `limit <email> <limit> <value>` | Gives it a limit of its own, such as `limits.machines 20`. The value `relay` makes it everyone's again. |
| `reset-two-factor <email>` | For someone who lost their second factor and their recovery codes. It works on an administrator's account too. |
| `clear-networks <email>` | Lifts an account's [limits on where it can be used from](/docs/accounts#limit-where-your-account-works). |
| `backup` | Backs up the database now, into the [backups' folder](#scheduled-backups). It counts as one of those kept. |
| `update`, `update --check` | Installs the newest release, or only looks for one. For a relay installed by hawk-setup. |

`status`, `users`, `limits`, `asking`, `groups`, `settings`, `machines`, `activity`, `invite`, `invites`
and `backup` take `--json`, for scripts. A command that fails says why and exits with something other
than 0.

These are the Admin tab's own actions: open dashboards close at once, and
each is in the activity log, as done by "the relay's terminal".

There's no password: the commands talk to the running relay through a
file beside the database, `admin.sock`, that answers only root and the
relay's own user. If the relay's data is somewhere else than
`/var/lib/hawk`, give its path with `--socket`. `HAWK_ADMIN_SOCKET` moves
it, and `HAWK_ADMIN_SOCKET=off` does without.

## Backups

What to keep:

- **The database** (`data/hawk.db`): accounts, machines, shares, sessions.
- **The secret key** (`data/secret.key`): 32 random bytes the relay makes
  on its first start. Two-factor secrets are encrypted with it.

A database restored without its key still works, but no one's
authenticator app does: the admin has to reset two-factor for every
account, and everyone sets it up again.

Keep the TLS key too: `/etc/hawk/tls/key.pem`, or `acme/key.pem` beside the
database when the relay gets its own certificate. A new key means a new pin, and every machine
refuses it until you update the pin on it.

### Scheduled backups

`hawk-setup` turns them on for a new relay, in `/var/lib/hawk/scheduled-backups`. Otherwise,
set `HAWK_BACKUP_DIR` and the relay backs the database up there itself,
every 24 hours, keeping the newest 7. Both numbers are [settings](#settings), under
**Admin → Keeping**. Each is a consistent copy taken while the relay
runs (SQLite's `VACUUM INTO`, which doesn't hold up sign-ins or views),
named for when it was taken, e.g. `hawk-20261025T081500Z.db`. It's
written under a temporary name, checked, and only then renamed, so a
file with that name is always a whole database. After a restart the next
one is due an interval after the newest there is. Each one, and each
failure, is in the log (`backup:`) and in the [metrics](#metrics).

**A backup is as sensitive as the database.** It holds password hashes,
the encrypted two-factor secrets and session hashes. The relay makes the
files readable by its own user only (`0600`, in a folder it creates as
`0700`), on Linux. Copy them somewhere else (another disk, another
machine) with the same care; a folder beside the database doesn't
survive losing the disk. The secret key isn't in them: keep it apart,
and keep it.

To restore: stop the relay, replace the database with a backup (and
delete any `hawk.db-wal` and `hawk.db-shm` beside it), start the relay.
What changed since that backup is gone: sessions and invites made since
don't exist any more, and machines enrolled since have to enroll again.

## Health checks and metrics

- **`GET /healthz`** answers `204` while the relay and its database are
  up, `503` otherwise. No body. For liveness checks and the updater.
- **`GET /readyz`** answers `200` with `{"status":"ok"}` when the relay
  can take clients, and `503` when it can't, including while it's
  stopping. For a load balancer.

Neither needs a sign-in, and neither says anything about the relay's
accounts, machines or release.

### Metrics

`GET /metrics`, in Prometheus' text format, is off unless asked for.
Either:

- **`HAWK_METRICS_TOKEN`** alone: on the relay's own port, for requests
  that send `Authorization: Bearer <token>` (anything else gets `401`).
  Use a long random token, at least 16 characters.
- **`HAWK_METRICS_ADDR`**: on a listener of its own, e.g.
  `127.0.0.1:9100`, plain HTTP, and not on the relay's port at all. With
  `HAWK_METRICS_TOKEN` as well, the token is asked for there too. The
  relay warns if it's on an address other machines can reach without one.

```yaml
# prometheus.yml
scrape_configs:
  - job_name: hawk-relay
    static_configs:
      - targets: ["127.0.0.1:9100"]
    # With HAWK_METRICS_TOKEN:
    # authorization:
    #   credentials: "<the token>"
```

| Metric | |
|---|---|
| `hawk_relay_build_info` | The release and protocol, as labels. |
| `hawk_relay_machines_connected`, `hawk_relay_dashboards_connected` | Connected now. |
| `hawk_relay_views{by}` | Views open now: `by="owner"` or `by="others"`. |
| `hawk_relay_bytes_total{peer,direction}` | Bytes over machine and dashboard sockets, `in` and `out`. |
| `hawk_relay_frames_dropped_total` | Video frames dropped for viewers that fell behind. |
| `hawk_relay_http_requests_total{route,class}` | Requests by route template (`/api/invites/{token}`, never the token) and `2xx`… `5xx`. |
| `hawk_relay_logins_total{result}`, `hawk_relay_mfa_failures_total` | Sign-ins that worked and failed; wrong second factors. |
| `hawk_relay_rate_limited_total` | Requests refused by the sign-in throttles. |
| `hawk_relay_addresses_refused_total` | Requests refused by the [address lists](#limit-who-can-connect). |
| `hawk_relay_audit_queue_depth`, `hawk_relay_audit_events_dropped_total` | The activity log's queue, and events it lost. |
| `hawk_relay_db_size_bytes` | The database's size. |
| `hawk_relay_backup_last_success_timestamp_seconds`, `hawk_relay_backups_total`, `hawk_relay_backup_failures_total` | With scheduled backups on. The timestamp starts from the newest backup already there, so it survives a restart. |

No metric names an account, a machine or an address.

## Stopping

On `SIGTERM` or `SIGINT` (Ctrl+C on Windows) the relay stops taking
connections and `/readyz` turns to `503`; requests in flight get up to 5
seconds to finish; machines and dashboards are disconnected as "going
away", and reconnect by themselves once it's back (machines at once,
dashboards on their usual backoff); the activity log writes out what's
queued (up to 3 seconds). Then it exits with `0`, within the 10 seconds
Docker and systemd give before they kill a process.

## Behind a reverse proxy

The relay can sit behind a proxy such as nginx or Caddy. The proxy must
pass WebSocket upgrades on `/v1/ws` (machines) and `/v1/dashboard`
(browsers), and keep the original `Host` header: the dashboard socket is
refused when the page's origin doesn't match it.

Two things to set up:

- **Pinning:** machines pin the key of the certificate *they* see. When
  the proxy terminates TLS, that's the proxy's key, so put the proxy's pin
  on machines, not the relay's.
- **Client addresses:** the limit on failed sign-ins, the list of sessions
  and the activity log all go by the client's address. Unless told
  otherwise the relay only sees the proxy's, so one person's failed
  sign-ins block everyone. Set `HAWK_TRUSTED_PROXIES` to the address the
  proxy connects from (`127.0.0.1` or `::1` on the same computer) and the
  relay takes the client's from the proxy's `X-Forwarded-For` header.

The proxy has to add the address it sees to `X-Forwarded-For`, as both
examples below do. With several proxies in a row, such as a CDN and then nginx, list the addresses of
all of them and set `HAWK_PROXY_HOPS` to how many there are.

List only the proxies' own addresses, not a network other computers are on:
whoever connects from a listed address can claim to be anyone. The header is
ignored from every other address.

On a server, `hawk-setup install relay` sets up the relay's side: choose
**Behind nginx, Caddy or another proxy** for the certificate (it's chosen
for you when something else has port 443), or give `--tls proxy`. It ends
with the lines below for your address, to add to the proxy yourself. Then
`hawk-setup status` says whether the proxy passes requests on, and its pin.

In both examples the proxy is on the relay's computer and has the
certificate, so the relay has none (it warns about that at startup) and
only listens locally. These are the settings `hawk-setup` makes, for a relay
set up another way:

```sh
HOST=127.0.0.1
PORT=8080
PUBLIC_URL=https://relay.example.com
HAWK_TRUSTED_PROXIES=127.0.0.1
```

### nginx

```nginx
map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}

server {
    listen 443 ssl;
    server_name relay.example.com;
    ssl_certificate     /etc/letsencrypt/live/relay.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/relay.example.com/privkey.pem;

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        # Live video: pass it on as it comes, and leave quiet connections open.
        proxy_buffering off;
        proxy_read_timeout 1h;
        proxy_send_timeout 1h;
    }
}
```

With certbot, add `--reuse-key` if any machine has a pin.

### Caddy

```caddy
relay.example.com {
    tls {
        reuse_private_keys
    }
    reverse_proxy 127.0.0.1:8080
}
```

Caddy gets the certificate, passes on WebSockets and adds
`X-Forwarded-For` by itself. `reuse_private_keys` is for machines that have
a pin: without it, each renewal comes with a new key, and they refuse it.
Machines without a pin check the certificate like a browser does, so you can
leave the `tls` block out if none has one.

## Logs

The relay logs to its output: `journalctl -u hawk-relay` when `hawk-setup`
installed it, `docker compose logs relay` in Docker. `RUST_LOG` sets how
much, `info` by default.

`HAWK_LOG_FORMAT=json` writes one JSON object per line instead, for a log
collector. A line about a request says which:

```json
{"timestamp":"2026-12-23T22:08:14.210263Z","level":"ERROR","detail":"database: disk I/O error","message":"internal error","target":"hawk_relay::error","span":{"client":"203.0.113.9","id":"0f8c1c5e9d6b4b6f8a3e2d1c0b9a8f7e","method":"GET","route":"/api/sessions","user_id":3,"name":"request"}}
```

- `id` is also in the answer's `x-request-id` header, so an error someone
  sees in their browser's network tools can be found in the log.
- `client` is their address, `user_id` the account when they're signed in.
  Lines about a machine or a dashboard have the request it connected with.
- To log every request, with its status and how long it took, set
  `RUST_LOG=info,hawk_relay::logs=debug`.

No password, code or token is ever logged, so a route is logged as
`/api/invites/{token}`, not the address itself. The one exception is the
link that creates the admin account, on a relay that has none yet: use it
before anyone else can read the log.

## Recommend settings for new machines

Whoever installs Hawk on their computer may not know what a setting opens, so setup
[recommends](/docs/machine#3-install-the-agent) starting with little. Your relay can recommend
less still, under **Admin → New machines**: only the main screen, no clipboard, or that new
access waits or has to be accepted.

![The Admin tab's New machines section, recommending no clipboard and that new access waits](images/recommended.png)

- **It can only be stricter than Hawk's own.** Setup ignores anything else, so a relay can't
  talk people into opening their computers.
- **It's a recommendation.** Whoever installs can choose otherwise, and sees what comes from
  the relay.
- Machines you already have keep their settings. Their settings
  [lists](/docs/machine-config#more-than-recommended) what's looser.

To decide for machines instead of recommending, use the
[settings of their fleet](/docs/fleets#settings).

## Limit who can connect

Two [settings](#settings) decide by address who can use the relay, under **Admin →
Security**. Both take addresses and networks, IPv4 and IPv6, with commas between them:

- **Addresses kept out**: these can't use the relay at all, neither
  dashboards nor machines. It wins over the other list.
- **Only these may open the dashboard**: nobody else can open it, sign
  in and watch. Machines aren't affected: they connect from wherever they are.

For a dashboard that only opens at home and at the office:
`192.168.1.0/24, 203.0.113.9, 2001:db8:12::/48`. A change also closes the dashboards and
machines that are connected from an address it no longer lets in.

List IPv6 networks too if your clients have IPv6: an IPv4 address says nothing
about them. Behind a reverse proxy, set `HAWK_TRUSTED_PROXIES`
[first](#behind-a-reverse-proxy), or every client is judged by the proxy's
address.

Someone who's refused sees their own address on the page, and the admin finds
it under **Admin → Activity** as "Address refused" (once an hour per address).
You can't save a list that leaves out your own address. If yours changes and you're locked
out, lift it on the relay's computer: `sudo /opt/hawk/hawk-relay unset security.dashboard-networks`.
