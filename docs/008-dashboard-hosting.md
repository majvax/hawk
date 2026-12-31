# Dashboard hosting

The dashboard is a static bundle, so it doesn't have to be served by the relay. Two modes exist side by side, and a relay owner picks which ones their relay accepts:

* **Same origin (default, what exists today):** the relay serves the dashboard itself. Sessions are an `HttpOnly`, `SameSite=Strict` cookie and the dashboard socket is refused from any other `Origin`. Nothing cross-site is possible, and nothing changes for existing setups.
* **Separate origin (opt-in):** the dashboard is hosted anywhere static (GitHub Pages, a CDN, another server) and the user enters their relay's address, which is kept in their browser only, along with their session. Cross-site cookies are unreliable (third-party cookie blocking and partitioning), so this mode uses bearer tokens instead:
  * Login returns a session token that the page keeps in `localStorage` and sends as `Authorization: Bearer …`. A WebSocket can't carry headers, so the dashboard socket authenticates with its first message.
  * The relay only answers origins its owner lists (e.g. `HAWK_ALLOWED_ORIGINS=https://you.github.io`), through CORS for the API and an `Origin` allow-list for the socket. With the list empty, the relay behaves exactly as in same-origin mode.
  * The relay needs a certificate browsers trust (a domain with Let's Encrypt, or an IP certificate): a page on HTTPS can't reach a self-signed relay without the user first accepting it by hand, which mobile browsers make impractical. A relay on a private address (`192.168.x.x`) also triggers the browser's local-network permission prompt.
  * Frontend and relay can be on different versions, so the dashboard handshake carries a protocol version and the dashboard says so plainly when a relay is too old or too new.

**Trust:** whoever serves the dashboard serves the code that sees the password, holds the session and handles every frame and keystroke. Same-origin keeps that with the relay owner. A separately hosted dashboard moves it to whoever controls that host. Anyone can host their own copy, so no third party has to be trusted. Since the stream is end-to-end encrypted, a dashboard the relay doesn't serve is also the stronger setup: a compromised relay can't hand out modified code to read the stream it relays.

[Hawk's app](../app/README.md) is neither: it isn't a web page, sends no `Origin`, and needs nothing in `HAWK_ALLOWED_ORIGINS`. It signs in with a bearer token as well.
