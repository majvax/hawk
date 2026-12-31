# Certificates

Browsers, Hawk's app and machines reach the relay over HTTPS, so it
needs a certificate. Which way to get one depends on what else runs on the
server, and on whether the internet can reach it.

| Your relay | Use |
|---|---|
| On a server of its own, with a domain | [Built in](#built-in): the relay gets it from Let's Encrypt |
| With a domain, but out of the internet's reach or on another port | [Through your DNS](#through-your-dns): built in too, checked in your domain's DNS |
| On a server where nginx or Caddy has port 443 | [Behind a reverse proxy](#behind-a-reverse-proxy) |
| With a certificate you already have | [Your own files](#your-own-files) |
| On a LAN, without a domain | [Self-signed](#self-signed) |

`hawk-setup install relay` asks which one, and can be run again to change
it.

## Built in

The relay gets a certificate from Let's Encrypt by itself, free, and
renews it when a third of its time is left. Nothing restarts and no one is
disconnected.

It needs:

- a domain that points to the server;
- port **443** open to the internet. Let's Encrypt connects there to check
  the domain is yours. Port 80 isn't used. If that can't be, see
  [Through your DNS](#through-your-dns).

With `hawk-setup`, choose **Let's Encrypt**, or:

```sh
hawk-setup install relay --public-url https://relay.example.com --tls letsencrypt
```

In a container or with a relay set up another way, set:

```sh
HAWK_ACME=on
PUBLIC_URL=https://relay.example.com
```

In a container, port 443 of the server has to lead to the relay's port,
as in `compose.yaml`, and the `./tls` volume isn't needed.

Turning it on accepts the
[Let's Encrypt terms](https://letsencrypt.org/repository/).

| Variable | What it sets |
|---|---|
| `HAWK_ACME` | `on` to get the certificate from Let's Encrypt. `off` by default. |
| `HAWK_ACME_EMAIL` | Your address, for Let's Encrypt to reach you about your account. Optional. |
| `HAWK_ACME_DNS` | A file with the keys to your domain's DNS, to check the domain there instead of on port 443. See [below](#through-your-dns). |
| `HAWK_ACME_DIRECTORY` | Another authority that speaks ACME, by the `https` address of its directory. `staging` is Let's Encrypt's for trying things out: browsers don't trust its certificates, and its limits are higher. |
| `HAWK_ACME_CA_FILE` | The certificate (PEM) to trust that authority by, when the system doesn't. |

### Until it works

Until the first certificate comes, the relay serves a self-signed one with
the same key: machines with its pin can connect, and browsers warn. It tries
again after 2 minutes, then less and less often, up to every 12 hours, since
Let's Encrypt limits failed attempts. Restart the relay to try at once.

`hawk-relay status` says why there's no certificate yet. Most often:

- **the domain doesn't lead to this server**, or its IPv6 address (`AAAA`
  record) leads elsewhere: Let's Encrypt prefers that one;
- **port 443 isn't open** in a firewall, or forwarded by the router;
- **something in between answers first**, such as a CDN or a proxy. Use the
  proxy's certificate then, or check [through your DNS](#through-your-dns);
- **the keys to your DNS are refused**, have expired, or are for another
  zone.

### The key stays

Machines can pin the relay's key, so the relay makes one key and keeps it
for every renewal. When it had certificate files before (`TLS_KEY_PATH`), it
goes on with their key, and pins stay valid.

The key, the certificate and the Let's Encrypt account are in the `acme`
folder beside the database, `/var/lib/hawk/acme` on a server. Back up
`key.pem`: see [Backups](/docs/relay#backups).

## Through your DNS

Let's Encrypt can also check that a domain is yours by looking for a record
in its DNS. The relay adds that record, waits until your name servers have
it, and removes it afterwards. Nothing has to reach the relay from the
internet, so this works on a home network, behind a VPN, and on any port.

The domain still has to lead to the relay for the people who use it, for
example with an `A` record for its address on your network.

With `hawk-setup`, choose **Let's Encrypt through your DNS** and fill in the
keys. Or write them in a file and give it:

```sh
hawk-setup install relay --public-url https://relay.example.com --tls letsencrypt --dns dns.toml
```

It's copied to `/etc/hawk/dns.toml`, which only root and the relay can read.
Installing again keeps it, and `--dns off` goes back to port 443. After
changing it by hand, restart the relay.

Without `hawk-setup`, set `HAWK_ACME_DNS` to the file's path, beside
`HAWK_ACME=on`. In a container, mount the file where it can be read by uid
65532:

```yaml
    environment:
      PUBLIC_URL: https://relay.example.com
      HAWK_ACME: "on"
      HAWK_ACME_DNS: /etc/hawk/dns.toml
    volumes:
      - ./dns.toml:/etc/hawk/dns.toml:ro
```

These keys can change your domain, so **limit them to the one zone**, as
shown for each provider.

### OVH

```toml
provider = "ovh"
endpoint = "ovh-eu"          # or ovh-ca, ovh-us
application_key = "…"
application_secret = "…"
consumer_key = "…"
```

Make the keys at
`https://eu.api.ovh.com/createToken/?GET=/domain/zone/example.com/*&POST=/domain/zone/example.com/*&DELETE=/domain/zone/example.com/*`,
with your domain in place of `example.com`: that asks for the rights the
relay needs and no others. Choose **Unlimited** validity, or renewals stop
when the keys expire.

### Cloudflare

```toml
provider = "cloudflare"
api_token = "…"
```

Make a token at [dash.cloudflare.com/profile/api-tokens](https://dash.cloudflare.com/profile/api-tokens)
from the **Edit zone DNS** template, for the one zone. It's a token, not the
account's global API key.

### Other providers, with acme.sh

[acme.sh](https://github.com/acmesh-official/acme.sh) has scripts for more
than 150 providers, and the relay can use them. Put it where the relay can
read it; it doesn't have to be installed:

```sh
git clone https://github.com/acmesh-official/acme.sh /opt/acme.sh
```

Then name the provider's script, and give it the variables
[its documentation](https://github.com/acmesh-official/acme.sh/wiki/dnsapi)
says to export:

```toml
provider = "acme.sh"
api = "dns_gandi_livedns"
path = "/opt/acme.sh"        # where it is, if it's elsewhere

[env]
GANDI_LIVEDNS_TOKEN = "…"
```

It needs a shell and curl, which the Docker image doesn't have. In a
container, use a built-in provider.

### Your own program

```toml
provider = "program"
path = "/usr/local/bin/my-dns"

[env]
TOKEN = "…"
```

It's run as `my-dns add _acme-challenge.relay.example.com <value>` to add a
TXT record, and `my-dns remove …` with the same two to remove it. Exit code 0
means it's done; otherwise, what it printed is shown by `hawk-relay status`.
It gets the variables in `[env]`, `PATH` and `HOME`, an empty folder it can
write in, and has two minutes.

Scripts and programs run as the relay's own user, with the limits of its
service.

### When it takes long

Most name servers have a new record within a minute or two. The relay asks
each of them every few seconds, for up to 10 minutes, before it has Let's
Encrypt look. If it can't ask them, because port 53 to the internet is
closed, it waits 2 minutes instead.

## Behind a reverse proxy

The proxy has the certificate and the relay has none. Caddy gets one by
itself; nginx needs certbot or files of your own. See
[Running the relay](/docs/relay#behind-a-reverse-proxy) for both, set up by
`hawk-setup` or by hand.

Machines see the proxy's key, so that's the one they pin.

## certbot

Before the relay could do it itself, `hawk-setup` used certbot. That still
works:

```sh
hawk-setup install relay --public-url https://relay.example.com --tls certbot --email you@example.com
```

certbot checks the domain over port **80**, which has to be open and free at
each renewal, and restarts the relay after it. To move to the built-in way,
install again with `--tls letsencrypt`: the key stays, and so do the pins.

## Your own files

From another authority, or a tool of your own:

```sh
hawk-setup install relay --public-url https://relay.example.com --tls existing --cert fullchain.pem --key privkey.pem
```

They're copied to `/etc/hawk/tls`. Without `hawk-setup`, point
`TLS_CERT_PATH` and `TLS_KEY_PATH` at them. The relay reads them when it
starts, so restart it after replacing them, and **keep the same key** if
machines have its pin.

## Self-signed

For a LAN, or to try things out. Machines accept it by its pin, and so
does Hawk's app: enter it under **Relay pin** when you sign in. Browsers warn
until it's trusted on each computer.

```sh
hawk-setup install relay --public-url https://192.168.1.20 --tls self-signed
```
