# Certificates

Browsers, the desktop app and machines reach the relay over HTTPS, so it
needs a certificate. Which way to get one depends on what else runs on the
server, and on whether the internet can reach it.

| Your relay | Use |
|---|---|
| On a server of its own, with a domain | [Built in](#built-in): the relay gets it from Let's Encrypt |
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
  the domain is yours. Port 80 isn't used.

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
  proxy's certificate then.

### The key stays

Machines can pin the relay's key, so the relay makes one key and keeps it
for every renewal. When it had certificate files before (`TLS_KEY_PATH`), it
goes on with their key, and pins stay valid.

The key, the certificate and the Let's Encrypt account are in the `acme`
folder beside the database, `/var/lib/hawk/acme` on a server. Back up
`key.pem`: see [Backups](/docs/relay#backups).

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

For a LAN, or to try things out. Machines accept it by its pin. Browsers
warn until it's trusted on each computer, and the desktop app refuses it.

```sh
hawk-setup install relay --public-url https://192.168.1.20 --tls self-signed
```
