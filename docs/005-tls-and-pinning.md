# TLS and pinning

The relay serves `https`/`wss` whenever it finds a cert and key — by
default in `relay/`, at `certs/dev-cert.pem` / `certs/dev-key.pem`, or wherever
`TLS_CERT_PATH` / `TLS_KEY_PATH` point. `relay/scripts/generate-dev-cert.sh`
generates a self-signed one for local dev. If neither is found it falls back to plain
`http`/`ws` with a logged warning — fine for a throwaway local test, never
for anything crossing a network you don't control. Note that hawk-service
always connects with `wss://`, so it can't reach a relay running without TLS.

The hawk-service client validates the server cert the normal way (via the
Windows trust store), so to point it at a local dev relay you need to import
`certs/dev-cert.pem` into that machine's **Trusted Root Certification
Authorities** store first. For anything beyond your own LAN, skip the
self-signed cert entirely and use one from a real CA (e.g. Let's Encrypt)
for an actual domain pointed at this server.

## Pinning

On top of the chain check, machines pin the relay's **TLS key**: the relay
logs `relay certificate pin` at startup (base64 SHA-256 of the
certificate's SubjectPublicKeyInfo) and the dashboard shows it with every
enrollment code. A machine with a pin refuses any other key, even from a
certificate that chains to a root it trusts (a rogue or corporate CA),
before sending its hello. With a pin, the pin is also all the trust it
needs: a self-signed certificate is accepted when it carries the pinned
key, without becoming a root on the machine.

Because it pins the key, not the certificate, renewing the certificate is
fine **as long as the key stays the same** (e.g. certbot `--reuse-key`). To
change the key: put the new key's pin on every machine first, alongside the
old one (`hawk-setup install machine --pin <old> --pin <new>`), then switch the relay
to it. A machine whose pins don't match logs `refusing ...: server key <pin>
is not pinned` and retries every 30s.
