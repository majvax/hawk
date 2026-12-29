# Security design

The mitigations around the encryption. To report a vulnerability, see
[SECURITY.md](../SECURITY.md). For people using Hawk, the same ground is
covered in [the user docs](../dashboard/docs/08-security.md).

* **Relay Authentication:** The cloud relay acts as the primary gatekeeper. Access requires strong authentication to prevent unauthorized remote sessions.
* **End-to-End Encryption (E2EE):** Video frames and input events are encrypted end-to-end between `hawk-agent` and your browser, and the relay only routes ciphertext. The relay is also not trusted to decide who may watch: the owner's browser signs every share, and the machine checks those signatures against the owner key it pinned at enrollment. Each view is an ECDH exchange signed by the viewer's identity key and by the machine's TPM key; frames use AES-256-GCM under a stream key that rotates when a viewer leaves. Passwords never reach the relay; the browser derives what it sends from them. Details in [End-to-end encryption](003-encryption.md).
* **Granular IPC & Shared Memory Hardening:**
  * **Strict DACLs (No Broad `AU` Grants):** Cross-session shared memory objects (`Global\`) and synchronization events (`CreateEvent`) created by the SYSTEM service must not grant blanket `Authenticated Users` (`AU`) access. Instead, construct explicit SDDL strings or programmatic DACLs granting permissions strictly to `NT AUTHORITY\SYSTEM` and the specific logged-on user's SID retrieved via `WTSQueryUserToken`.
  * **Double-Buffering & State Validation:** Use double-buffered (ping-pong) shared memory paired with named Win32 events (`SetEvent` / `WaitForSingleObject`) with reasonable timeouts (e.g., 50–100ms) to prevent deadlock or race conditions if one process crashes or hangs mid-write.
* **Channel Separation (Control vs. Data):**
  * **Shared Memory (`CreateFileMapping` + `MapViewOfFile`):** Exclusively utilized for zero-copy transmission of bulk frame buffers.
  * **Named Pipes (`CreateNamedPipe`):** Retained for low-frequency control signaling, heartbeats, and input ingestion, isolated using strict pipe security descriptors and `PIPE_REJECT_REMOTE_CLIENTS`. Video and input get a pipe each, one-directional and in opposite directions, so a stalled video reader can never hold up input (or the other way round): `hawk-capture-<pid>-<n>` carries encoded frames up, `hawk-input-<pid>-<n>` carries input events down, one fixed-size message per event.
* **Self-Signed Scope & Isolation:** The custom root certificate generated for `uiAccess` signing is restricted strictly to the local machine's `Root` and `TrustedPublisher` stores and must never be distributed or imported onto foreign devices.
* **TLS Public Key Pinning (Anti-MITM):** The background service and capture helper do not rely solely on the Windows root trust store. They implement **SPKI (Subject Public Key Info) SHA-256 pinning** on outbound TLS/WSS connections to the relay server. Any connection where the server's public key hash does not match the embedded pin is immediately dropped, thwarting DNS hijacking, malicious proxies, and compromised root Certificate Authorities.
* **Hardware-Bound Identity via TPM 2.0:** The SYSTEM service leverages the **Microsoft Platform Crypto Provider** (ncrypt) to generate an asymmetric device identity key directly inside the motherboard's physical TPM. The private key is non-exportable and never enters system RAM or disk storage. During relay connection handshakes, the service signs authentication challenges entirely within the secure cryptoprocessor, preventing device spoofing even in the event of local disk imaging or storage theft.

## Client addresses

Sign-in limits, sessions and the audit log go by the client's address, so a
client mustn't be able to choose it. The relay (`relay/src/client_ip.rs`)
uses the TCP peer's, and reads `X-Forwarded-For` only when that peer is in
`HAWK_TRUSTED_PROXIES`. It then follows the header from the right, at most
`HAWK_PROXY_HOPS` entries, stopping at the first address that isn't a trusted
proxy. Counting hops alone wouldn't do: with two proxies, someone reaching
the inner one directly could have an entry they wrote themselves believed.
When the header is missing or malformed, the address is the last proxy's
reached, never one the client sent. A `/0` network is refused at startup.

## Address lists

Two scopes, both judged by the same rules (deny wins, a non-empty allow list
refuses the rest, an unknown client address is refused): the relay's, from
its settings, and each account's own.

`relay/src/access.rs` judges every request by its client address before any
handler runs. Both lists are settings of the relay, so they change without a restart, and a
change closes the connections it no longer allows. The deny list is for everyone and wins.
The dashboard's list, when set, refuses whatever it doesn't name on
every path but `/v1/ws` (machines prove who they are with a key, and a laptop
that travels would cut itself off) and `/metrics` (which has its own token).
`/healthz` and `/readyz` always answer.

It fails closed: when a trusted proxy doesn't name the client, the request is
refused if any list is set, even if the proxy's own address is allowed. A
mistake in a list stops the relay from starting. Refusals are logged and
audited at most once an hour per address, for up to 1024 addresses at a time,
so someone being refused can't flood the log; the metrics count all of them.

An account's lists (`relay/src/account_networks.rs`) are checked wherever a
session is loaded, so a stolen session is worth nothing elsewhere: it gets the
same 401 as no session, isn't deleted, and works again from an allowed
address. A sign-in is told why only after the right password. Changing the
lists takes a step-up, closes dashboards open from addresses no longer
allowed, and can't shut out the address it's done from. The admin can clear
another account's lists, not read or set them.
